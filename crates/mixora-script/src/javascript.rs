use std::cell::RefCell;
use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;

use rquickjs::context::EvalOptions;
use rquickjs::{
    CatchResultExt, CaughtError, Context, Ctx, Error, Exception, Function, Object, Promise,
    Runtime, Value,
};
use serde_json::Value as Json;

use crate::{Host, MEMORY, milliseconds};

const STACK: usize = 512 * 1024;
const NAME: &str = "line";

/// Counted from one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub line: u32,
    pub column: u32,
}

#[derive(Debug)]
pub struct Failure {
    pub place: Option<Place>,
    pub message: String,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(place) = self.place {
            write!(f, "line {}: ", place.line)?;
        }
        f.write_str(&self.message)
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        let message = match error {
            Error::WouldBlock => "the script waits for something that never happens".into(),
            other => other.to_string(),
        };
        Self {
            place: None,
            message,
        }
    }
}

impl From<CaughtError<'_>> for Failure {
    fn from(error: CaughtError<'_>) -> Self {
        match error {
            CaughtError::Error(error) => error.into(),
            CaughtError::Exception(error) => exception(&error),
            CaughtError::Value(value) => thrown(&value),
        }
    }
}

fn exception(error: &Exception<'_>) -> Failure {
    let kind = error.as_object().get::<_, String>("name");
    let message = error.message().unwrap_or_default();
    let message = match kind {
        Ok(kind) if kind != "Error" => format!("{kind}: {message}"),
        _ => message,
    };
    Failure {
        place: error.stack().and_then(|stack| place(&stack)),
        message,
    }
}

fn thrown(value: &Value<'_>) -> Failure {
    if let Some(error) = value.as_exception() {
        return exception(error);
    }
    // Without memory left for an error, the engine throws null.
    if value.is_null() {
        return Failure {
            place: None,
            message: "the script used too much memory, or it threw null".into(),
        };
    }
    let text = value.as_string().and_then(|text| text.to_string().ok());
    let text = text.or_else(|| {
        let json = value.ctx().json_stringify(value).ok()??;
        json.to_string().ok()
    });
    Failure {
        place: None,
        message: text.unwrap_or_else(|| "the script failed".into()),
    }
}

/// Where the script was, from "at name (line:3:14)".
fn place(stack: &str) -> Option<Place> {
    stack.split(NAME).skip(1).find_map(|rest| {
        let mut numbers = rest.strip_prefix(':')?.split(|c: char| !c.is_ascii_digit());
        Some(Place {
            line: numbers.next()?.parse().ok()?,
            column: numbers.next().and_then(|n| n.parse().ok()).unwrap_or(1),
        })
    })
}

pub fn run(code: &str, host: &Rc<dyn Host>) -> Result<(), Failure> {
    let runtime = Runtime::new()?;
    runtime.set_memory_limit(MEMORY);
    runtime.set_max_stack_size(STACK);
    let h = Rc::clone(host);
    runtime.set_interrupt_handler(Some(Box::new(move || h.stopped())));
    let rejected = Rejected::default();
    watch_rejections(&runtime, &rejected);
    let context = Context::full(&runtime)?;
    context.with(|ctx| {
        prepare(&ctx, host).catch(&ctx)?;
        execute(&ctx, code).catch(&ctx).map_err(Failure::from)
    })?;
    match rejected.take().into_iter().next() {
        Some((_, failure)) => Err(failure),
        None => Ok(()),
    }
}

type Rejected = Rc<RefCell<Vec<(u64, Failure)>>>;

/// An error in an `async` function nobody waits for would otherwise be lost.
fn watch_rejections(runtime: &Runtime, rejected: &Rejected) {
    let rejected = Rc::clone(rejected);
    runtime.set_host_promise_rejection_tracker(Some(Box::new(
        move |_, promise, reason, handled| {
            let mut hasher = DefaultHasher::new();
            promise.hash(&mut hasher);
            let promise = hasher.finish();
            let failure = (!handled).then(|| thrown(&reason));
            let mut rejected = rejected.borrow_mut();
            rejected.retain(|(other, _)| *other != promise);
            rejected.extend(failure.map(|failure| (promise, failure)));
        },
    )));
}

fn execute(ctx: &Ctx<'_>, code: &str) -> rquickjs::Result<()> {
    let mut options = EvalOptions::default();
    options.promise = true;
    options.filename = Some(NAME.into());
    let script: Promise<'_> = ctx.eval_with_options(code, options)?;
    script.finish::<Value<'_>>()?;
    // What it started without waiting for it.
    if let Err(error) = ctx.drain_jobs() {
        let value = error.into_value(ctx)?;
        return Err(ctx.throw(value));
    }
    Ok(())
}

fn prepare(ctx: &Ctx<'_>, host: &Rc<dyn Host>) -> rquickjs::Result<()> {
    let bridge = Object::new(ctx.clone())?;
    let h = Rc::clone(host);
    let apply = move |ctx: Ctx<'_>, action: String| {
        let action = serde_json::from_str(&action).map_err(|e| e.to_string());
        answer(&ctx, action.and_then(|action| h.apply(action)))
    };
    bridge.set("apply", Function::new(ctx.clone(), apply)?)?;
    let h = Rc::clone(host);
    let state = move |ctx: Ctx<'_>| answer(&ctx, h.state());
    bridge.set("state", Function::new(ctx.clone(), state)?)?;
    let h = Rc::clone(host);
    let next_event = move |limit: Option<f64>| {
        let event = h.next_event(limit.map(milliseconds));
        event.unwrap_or(Json::Null).to_string()
    };
    bridge.set("next_event", Function::new(ctx.clone(), next_event)?)?;
    let h = Rc::clone(host);
    let sleep = move |time: f64| h.sleep(milliseconds(time));
    bridge.set("sleep", Function::new(ctx.clone(), sleep)?)?;
    let h = Rc::clone(host);
    let log = move |text: String| h.log(text);
    bridge.set("log", Function::new(ctx.clone(), log)?)?;
    let mut options = EvalOptions::default();
    options.filename = Some("mixora".into());
    let prelude: Function<'_> = ctx.eval_with_options(include_str!("prelude.js"), options)?;
    prelude.call((bridge,))
}

fn answer(ctx: &Ctx<'_>, result: Result<Json, String>) -> rquickjs::Result<String> {
    match result {
        Ok(value) => Ok(value.to_string()),
        Err(e) => Err(Exception::throw_message(ctx, &e)),
    }
}
