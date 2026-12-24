use std::rc::Rc;

use mlua::chunk::ChunkMode;
use mlua::serde::ser::Options as SerializeOptions;
use mlua::{
    Error, HookTriggers, Lua, LuaOptions, LuaSerdeExt, LuaString, StdLib, Table, Value, VmState,
};
use serde_json::{Map, Value as Json};

use crate::{Host, MEMORY, milliseconds};

const CHECK_EVERY: u32 = 1000;
const MAX_DEPTH: usize = 64;
const MAX_VALUES: usize = 100_000;

pub fn run(code: &str, host: Rc<dyn Host>) -> Result<(), String> {
    let lua = new(host).map_err(|e| message(&e))?;
    let chunk = lua.load(code).set_name("=line").set_mode(ChunkMode::Text);
    chunk.exec().map_err(|e| message(&e))
}

fn new(host: Rc<dyn Host>) -> mlua::Result<Lua> {
    let libraries = StdLib::TABLE
        | StdLib::STRING
        | StdLib::MATH
        | StdLib::UTF8
        | StdLib::COROUTINE
        | StdLib::OS;
    let lua = Lua::new_with(libraries, LuaOptions::new().catch_rust_panics(false))?;
    let bridge = bridge(&lua, &host)?;
    let prelude = lua.load(include_str!("prelude.lua")).set_name("=mixora");
    prelude.call::<()>((bridge, lua.array_metatable()))?;
    lua.set_memory_limit(MEMORY)?;
    let triggers = HookTriggers::new().every_nth_instruction(CHECK_EVERY);
    lua.set_global_hook(triggers, move |_, _| {
        if host.stopped() {
            return Err(Error::runtime("stopped"));
        }
        Ok(VmState::Continue)
    })?;
    Ok(lua)
}

/// Failures are returned, so the prelude can name the line of the script.
fn bridge(lua: &Lua, host: &Rc<dyn Host>) -> mlua::Result<Table> {
    let table = lua.create_table()?;
    let h = Rc::clone(host);
    let apply = lua.create_function(move |lua, action: Value| {
        let applied = to_json(lua, &action, 0, &mut 0).and_then(|action| h.apply(action));
        answer(lua, applied)
    })?;
    table.set("apply", apply)?;
    let h = Rc::clone(host);
    table.set(
        "state",
        lua.create_function(move |lua, ()| answer(lua, h.state()))?,
    )?;
    let h = Rc::clone(host);
    let next_event = lua.create_function(move |lua, limit: Option<f64>| {
        let event = h.next_event(limit.map(milliseconds));
        event.map(|e| to_lua(lua, &e)).transpose()
    })?;
    table.set("next_event", next_event)?;
    let h = Rc::clone(host);
    let sleep = lua.create_function(move |_, time: f64| {
        h.sleep(milliseconds(time));
        Ok(())
    })?;
    table.set("sleep", sleep)?;
    let h = Rc::clone(host);
    let log = lua.create_function(move |_, text: LuaString| {
        h.log(text.to_string_lossy());
        Ok(())
    })?;
    table.set("log", log)?;
    let h = Rc::clone(host);
    table.set(
        "stopped",
        lua.create_function(move |_, ()| Ok(h.stopped()))?,
    )?;
    Ok(table)
}

fn answer(lua: &Lua, result: Result<Json, String>) -> mlua::Result<(Value, Option<String>)> {
    match result {
        Ok(value) => Ok((to_lua(lua, &value)?, None)),
        Err(e) => Ok((Value::Nil, Some(e))),
    }
}

fn to_lua(lua: &Lua, value: &Json) -> mlua::Result<Value> {
    let options = SerializeOptions::new()
        .serialize_none_to_null(false)
        .serialize_unit_to_null(false);
    lua.to_value_with(value, options)
}

fn to_json(lua: &Lua, value: &Value, depth: usize, count: &mut usize) -> Result<Json, String> {
    *count += 1;
    if depth > MAX_DEPTH || *count > MAX_VALUES {
        return Err("this table is too large".into());
    }
    Ok(match value {
        Value::Nil => Json::Null,
        Value::Boolean(value) => Json::from(*value),
        Value::Integer(value) => Json::from(*value),
        Value::Number(value) => number(*value),
        Value::String(text) => Json::from(text.to_string_lossy()),
        Value::Table(table) => {
            let list = table.metatable() == Some(lua.array_metatable());
            if list || table.raw_len() > 0 {
                let mut values = Vec::new();
                for value in table.sequence_values::<Value>() {
                    let value = value.map_err(|e| message(&e))?;
                    values.push(to_json(lua, &value, depth + 1, count)?);
                }
                return Ok(Json::Array(values));
            }
            let mut fields = Map::new();
            for pair in table.pairs::<Value, Value>() {
                let (key, value) = pair.map_err(|e| message(&e))?;
                let Value::String(key) = key else {
                    return Err("the names in this table must be text".into());
                };
                let value = to_json(lua, &value, depth + 1, count)?;
                fields.insert(key.to_string_lossy(), value);
            }
            Json::Object(fields)
        }
        other => return Err(format!("an action cannot hold a {}", other.type_name())),
    })
}

/// In Lua, 10 / 2 is 5.0, but an input is number 5.
#[expect(clippy::cast_possible_truncation, reason = "checked before")]
fn number(value: f64) -> Json {
    const EXACT: f64 = 9_007_199_254_740_992.0;
    if value.fract() == 0.0 && value.abs() <= EXACT {
        Json::from(value as i64)
    } else {
        Json::from(value)
    }
}

fn message(error: &Error) -> String {
    match error {
        Error::CallbackError { cause, .. } => message(cause),
        Error::MemoryError(_) => "the script used too much memory".into(),
        Error::RuntimeError(text) | Error::SyntaxError { message: text, .. } => {
            let end = text.find("\nstack traceback:").unwrap_or(text.len());
            // Lua names the code before the line: "line:3: …".
            match text[..end].strip_prefix("line:") {
                Some(rest) => format!("line {rest}"),
                None => text[..end].to_owned(),
            }
        }
        other => other.to_string(),
    }
}
