use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use mixora_core::ScriptLanguage::{self, JavaScript, Lua, TypeScript};
use mixora_script::Host;
use serde_json::{Value, json};

const ALL: [ScriptLanguage; 3] = [Lua, JavaScript, TypeScript];

#[derive(Default)]
struct Fake {
    applied: RefCell<Vec<Value>>,
    log: RefCell<Vec<String>>,
    slept: Cell<Duration>,
    stop_at: Cell<Option<Instant>>,
}

impl Host for Fake {
    fn apply(&self, action: Value) -> Result<Value, String> {
        if action["action"] == "refused" {
            return Err("there is no such input".into());
        }
        self.applied.borrow_mut().push(action);
        Ok(json!([{ "event": "program_changed", "input": 2, "note": null, "list": [] }]))
    }

    fn state(&self) -> Result<Value, String> {
        Ok(json!({ "program": 1, "inputs": [{ "id": 1, "name": "Camera" }], "preview": null }))
    }

    fn next_event(&self, limit: Option<Duration>) -> Option<Value> {
        let event = json!({ "event": "input_added", "input": 7 });
        limit.is_none().then_some(event)
    }

    fn sleep(&self, time: Duration) {
        self.slept.set(self.slept.get() + time);
    }

    fn log(&self, text: String) {
        self.log.borrow_mut().push(text);
    }

    fn stopped(&self) -> bool {
        self.stop_at.get().is_some_and(|at| Instant::now() >= at)
    }
}

fn run(language: ScriptLanguage, code: &str) -> (Rc<Fake>, Result<(), String>) {
    let host = Rc::new(Fake::default());
    let result = mixora_script::run(language, code, Rc::clone(&host) as Rc<dyn Host>);
    (host, result)
}

fn log(language: ScriptLanguage, code: &str) -> Vec<String> {
    let (host, result) = run(language, code);
    result.unwrap();
    host.log.take()
}

fn error(language: ScriptLanguage, code: &str) -> String {
    run(language, code).1.unwrap_err()
}

#[test]
fn a_script_controls_the_show_in_each_language() {
    let lua = r#"
        local events = mixora.apply({ action = "set_preview", input = 10 / 2 })
        mixora.cut()
        mixora.set_volume({ input = 1, volume = 0.5, buses = mixora.list(), only = { 1, 2 } })
        local state = mixora.state()
        mixora.sleep(250)
        print(events[1].input, events[1].note, state.inputs[1].name, state.preview)
        mixora.log(mixora.next_event().input, mixora.next_event(10))
    "#;
    let js = r#"
        const events = mixora.apply({ action: "set_preview", input: 10 / 2 });
        mixora.cut();
        mixora.set_volume({ input: 1, volume: 0.5, buses: [], only: [1, 2] });
        const state = mixora.state();
        mixora.sleep(250);
        console.log(events[0].input, events[0].note, state.inputs[0].name, state.preview);
        mixora.log(mixora.next_event().input, mixora.next_event(10));
    "#;
    for (language, code, nothing) in [(Lua, lua, "nil"), (JavaScript, js, "null")] {
        let (host, result) = run(language, code);
        result.unwrap();
        let expected = json!([
            { "action": "set_preview", "input": 5 },
            { "action": "cut" },
            { "action": "set_volume", "input": 1, "volume": 0.5, "buses": [], "only": [1, 2] },
        ]);
        assert_eq!(Value::from(host.applied.take()), expected, "{language:?}");
        let lines = [
            format!("2 {nothing} Camera {nothing}"),
            format!("7 {nothing}"),
        ];
        assert_eq!(host.log.take(), lines);
        assert_eq!(host.slept.get(), Duration::from_millis(250));
    }
}

#[test]
fn typescript_loses_its_types_and_keeps_its_lines() {
    let code = r"
        interface Input { id: number; name: string }
        enum Side { Left = 1, Right }
        const inputs: Input[] = mixora.state().inputs;
        const wait = async (time: number): Promise<number> => time;
        await wait(5 as number);
        console.log(inputs[0]!.name, Side.Right, Side[1]);
    ";
    assert_eq!(log(TypeScript, code), ["Camera 2 Left"]);
    let code = "interface A {\n  a: number;\n}\n\nconst a: A = { a: 1 };\nmixora.refused();\n";
    let failed = error(TypeScript, code);
    assert_eq!(failed, "line 6: there is no such input");
    let failed = error(TypeScript, "let a = 1;\nlet b: = 2;");
    assert!(failed.starts_with("line 2: "), "{failed}");
}

#[test]
fn an_error_names_its_line_and_can_be_caught() {
    let lua = "\nlocal x = 1\nmixora.refused()";
    assert_eq!(error(Lua, lua), "line 3: there is no such input");
    let nested = "\nlocal function f()\n  mixora.apply({ action = 'refused' })\nend\nf()";
    assert_eq!(error(Lua, nested), "line 3: there is no such input");
    let js = "\nconst x = 1;\nmixora.refused();";
    assert_eq!(error(JavaScript, js), "line 3: there is no such input");
    assert!(error(Lua, "x = = 1").starts_with("line 1: "));
    assert!(error(JavaScript, "let x;\nlet = = 1").starts_with("line 2: SyntaxError"));
    let failed = error(JavaScript, "\nnothing.here()");
    assert!(
        failed.starts_with("line 2: ReferenceError: nothing"),
        "{failed}"
    );
    assert_eq!(error(JavaScript, "throw 'enough'"), "enough");
    assert_eq!(error(Lua, "error('enough', 0)"), "enough");
    let lua = "local ok, e = pcall(mixora.refused)\nprint(ok, e)";
    assert_eq!(log(Lua, lua), ["false there is no such input"]);
    let js = "try { mixora.refused() } catch (e) { console.log(e.message) }";
    assert_eq!(log(JavaScript, js), ["there is no such input"]);
}

#[test]
fn async_functions_run_to_their_end() {
    let code = "const f = async () => { await null; console.log('late') }; f();";
    assert_eq!(log(JavaScript, code), ["late"]);
    let code = "const f = async () => { await null;\n throw new Error('lost') }; f();";
    assert_eq!(error(JavaScript, code), "line 2: lost");
    let code = "const p = Promise.reject(1); p.catch(() => console.log('caught'));";
    assert_eq!(log(JavaScript, code), ["caught"]);
    let failed = error(JavaScript, "await new Promise(() => {})");
    assert!(failed.contains("never happens"), "{failed}");
    assert_eq!(log(JavaScript, "await mixora; console.log(1)"), ["1"]);
}

#[test]
fn a_stopped_script_ends_whatever_it_does() {
    let lua = [
        "while true do end",
        "while true do pcall(function() while true do end end) end",
        "while true do xpcall(function() while true do end end, function() while true do end end) end",
        "local c = coroutine.wrap(function() while true do end end) while true do pcall(c) end",
        "while true do coroutine.resume(coroutine.create(function() while true do end end)) end",
        "while true do pcall(mixora.sleep, 1) end",
        "table.sort({ 1, 2, 3 }, function() while true do end end)",
        "string.gsub('a', 'a', function() while true do end end)",
    ];
    let js = [
        "while (true) {}",
        "while (true) { try { while (true) {} } catch {} finally { while (true) {} } }",
        "const f = async () => { while (true) await null }; await f();",
        "const f = async () => { while (true) await null }; f();",
        "while (true) { try { mixora.refused() } catch {} }",
        "/(a+)+$/.test('a'.repeat(40) + 'b')",
        "[2, 1].sort(() => { while (true) {} })",
    ];
    let lua = lua.map(|code| (Lua, code));
    let js = js.map(|code| (JavaScript, code));
    for (language, code) in lua.into_iter().chain(js) {
        let host = Rc::new(Fake::default());
        let started = Instant::now();
        host.stop_at.set(Some(started + Duration::from_millis(50)));
        let result = mixora_script::run(language, code, Rc::clone(&host) as Rc<dyn Host>);
        assert!(result.is_err(), "{code}");
        assert!(started.elapsed() < Duration::from_secs(5), "{code}");
    }
}

#[test]
fn a_script_cannot_reach_the_computer() {
    let names = "io require package debug dofile loadfile load collectgarbage";
    for name in names.split(' ') {
        let code = format!("assert({name} == nil)");
        assert_eq!(run(Lua, &code).1, Ok(()), "{name}");
    }
    let code = "for name in pairs(os) do assert(name == 'time' or name == 'date' or name == 'clock', name) end";
    assert_eq!(log(Lua, code), [""; 0]);
    let finalizer = error(Lua, "setmetatable({}, { __gc = function() end })");
    assert!(finalizer.contains("__gc is not supported"), "{finalizer}");
    let binary = error(Lua, "\u{1b}Lua");
    assert!(binary.contains("binary"), "{binary}");
    let names = "std os require process fetch XMLHttpRequest Deno Worker scriptArgs print";
    for name in names.split(' ') {
        let code = format!("console.log(typeof {name})");
        assert_eq!(log(JavaScript, &code), ["undefined"], "{name}");
    }
    for language in [JavaScript, TypeScript] {
        for code in [
            "import 'fs'",
            "import * as os from 'os'; os.x",
            "await import('os')",
        ] {
            assert!(run(language, code).1.is_err(), "{code}");
        }
    }
}

#[test]
fn a_script_cannot_use_up_the_memory() {
    let endless = "local t = {} while true do t[#t + 1] = ('x'):rep(100000) .. #t end";
    let failed = error(Lua, endless);
    assert!(failed.contains("memory"), "{failed}");
    for size in [1, 10, 100, 1000, 100_000] {
        let endless =
            format!("const t = []; while (true) t.push(new Array({size}).fill(t.length))");
        let failed = error(JavaScript, &endless);
        assert!(failed.contains("memory"), "{size}: {failed}");
    }
    let loops = "local t = {} t.t = t mixora.apply(t)";
    assert_eq!(error(Lua, loops), "line 1: this table is too large");
    let wide = "local t = { 1 } for _ = 1, 60 do t = { t, t } end mixora.apply(t)";
    assert_eq!(error(Lua, wide), "line 1: this table is too large");
    assert!(error(JavaScript, "const t = {}; t.t = t; mixora.apply(t)").contains("circular"));
    let failed = error(Lua, "local function f() return 1 + f() end f()");
    let ended = failed.contains("overflow") || failed.contains("memory");
    assert!(ended, "{failed}");
    let failed = error(JavaScript, "const f = () => 1 + f(); f()");
    assert!(failed.contains("stack"), "{failed}");
}

#[test]
fn deeply_nested_code_does_no_harm() {
    const SIZE: usize = 64 * 1024;
    for part in [
        "(", "[", "{", "!", "a=>", "- ", "a?", "a.b(", "if(a)", "{a:", "`${", "<A>", "a+",
    ] {
        let code = part.repeat(SIZE / part.len());
        for language in ALL {
            let _ = run(language, &code);
        }
    }
    let half = SIZE / 2 - 8;
    let whole = [("(", ")"), ("[", "]")]
        .map(|(open, close)| format!("x = {}1{}", open.repeat(half), close.repeat(half)));
    let more = [
        format!("x = {}1", "!".repeat(SIZE - 8)),
        format!("x = {}1", "a=>".repeat(SIZE / 3 - 8)),
        format!("type A = {}1{}", "[".repeat(half), "]".repeat(half)),
        format!("x = 1{}", "+1".repeat(half)),
    ];
    for code in whole.into_iter().chain(more) {
        for language in ALL {
            let _ = run(language, &code);
        }
    }
}
