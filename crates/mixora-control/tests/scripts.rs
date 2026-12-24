mod common;

use std::time::{Duration, Instant};

use common::start;
use mixora_control::ScriptRunner;
use mixora_core::{Action, InputId, InputSource, Rgba, Script, ScriptLanguage, ScriptRun, Show};
use mixora_engine::EngineHandle;

fn apply(engine: &EngineHandle, action: Action) {
    engine.controller().apply(action).unwrap();
}

fn run(engine: &EngineHandle, language: ScriptLanguage, code: &str) {
    let script = Script {
        name: "Test".into(),
        language,
        code: code.into(),
    };
    apply(engine, Action::SetScript { script });
    let name = "Test".into();
    apply(engine, Action::RunScript { name });
}

fn until(engine: &EngineHandle, what: &str, reached: impl Fn(&Show, &ScriptRun) -> bool) {
    let start = Instant::now();
    loop {
        let show = engine.controller().show().unwrap();
        let run = show.script_run("Test").cloned().unwrap_or_default();
        if reached(&show, &run) {
            return;
        }
        let late = start.elapsed() > Duration::from_secs(15);
        assert!(!late, "{what}: {run:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn stop(engine: &EngineHandle) {
    let name = "Test".into();
    apply(engine, Action::StopScript { name });
}

fn add_color(engine: &EngineHandle, name: &str) {
    let source = InputSource::Color { color: Rgba::BLACK };
    let name = name.into();
    apply(engine, Action::AddInput { name, source });
}

#[tokio::test(flavor = "multi_thread")]
async fn every_language_controls_the_show() {
    let Some((engine, _)) = start().await else {
        return;
    };
    let _runner = ScriptRunner::start(engine.controller()).unwrap();
    add_color(&engine, "One");
    let lua = r#"
        mixora.set_preview({ input = mixora.state().inputs[1].id })
        mixora.cut()
        mixora.log("lua", mixora.state().program)
    "#;
    let javascript = r#"
        const [one] = mixora.state().inputs;
        mixora.rename_input({ input: one.id, name: "Two" });
        console.log("js", mixora.state().inputs[0].name);
    "#;
    let typescript = r#"
        const name: string = "Three";
        mixora.apply({ action: "rename_input", input: 1, name });
        console.log("ts", mixora.state().inputs[0].name);
    "#;
    for (language, code, said) in [
        (ScriptLanguage::Lua, lua, "lua 1"),
        (ScriptLanguage::JavaScript, javascript, "js Two"),
        (ScriptLanguage::TypeScript, typescript, "ts Three"),
    ] {
        run(&engine, language, code);
        until(&engine, said, |_, run| !run.running);
        let show = engine.controller().show().unwrap();
        let run = show.script_run("Test").unwrap();
        assert_eq!(run.error, None);
        assert_eq!(run.log, [said]);
        assert_eq!(show.program(), Some(InputId(1)));
    }
    engine.stop().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_script_answers_events() {
    let Some((engine, _)) = start().await else {
        return;
    };
    let _runner = ScriptRunner::start(engine.controller()).unwrap();
    let code = r#"
        mixora.log("ready")
        while true do
          local event = mixora.next_event()
          if event.event == "input_added" then mixora.log("new") end
        end
    "#;
    run(&engine, ScriptLanguage::Lua, code);
    until(&engine, "ready", |_, run| run.log == ["ready"]);
    add_color(&engine, "One");
    until(&engine, "answer", |_, run| run.log == ["ready", "new"]);
    stop(&engine);
    until(&engine, "stopped", |_, run| !run.running);
    engine.stop().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mistake_is_reported_with_its_line() {
    let Some((engine, _)) = start().await else {
        return;
    };
    let _runner = ScriptRunner::start(engine.controller()).unwrap();
    run(&engine, ScriptLanguage::Lua, "\nmixora.cut({})\nnothing()");
    until(&engine, "error", |_, run| {
        run.error.as_ref().is_some_and(|e| e.contains("line "))
    });
    run(
        &engine,
        ScriptLanguage::JavaScript,
        "mixora.set_program({ input: 99 })",
    );
    until(&engine, "refused", |_, run| {
        !run.running && run.error.as_ref().is_some_and(|e| e.contains("99"))
    });
    engine.stop().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_script_does_no_more() {
    let Some((engine, _)) = start().await else {
        return;
    };
    let runner = ScriptRunner::start(engine.controller()).unwrap();
    // Asleep, busy without end, and hiding from being stopped.
    for code in [
        "mixora.log('on') mixora.sleep(300) mixora.add_input({ name = 'Late', source = { type = 'color', color = { 0, 0, 0, 255 } } })",
        "mixora.log('on') while true do end",
        "mixora.log('on') while true do pcall(mixora.sleep, 5) end",
    ] {
        run(&engine, ScriptLanguage::Lua, code);
        until(&engine, "on", |_, run| run.log == ["on"]);
        stop(&engine);
        until(&engine, "stopped", |_, run| {
            !run.running && run.error.is_none()
        });
    }
    std::thread::sleep(Duration::from_millis(500));
    let show = engine.controller().show().unwrap();
    assert_eq!(show.inputs(), []);

    // The next one runs all the same.
    run(&engine, ScriptLanguage::Lua, "mixora.log('again')");
    until(&engine, "again", |_, run| {
        !run.running && run.log == ["again"]
    });
    drop(runner);
    engine.stop().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn scripts_follow_to_another_show() {
    let Some((first, _)) = start().await else {
        return;
    };
    let Some((second, _)) = start().await else {
        return;
    };
    let runner = ScriptRunner::start(first.controller()).unwrap();
    run(&first, ScriptLanguage::Lua, "mixora.log('first')");
    until(&first, "first", |_, run| run.log == ["first"]);
    first.stop().unwrap();
    runner.switch_show(second.controller()).unwrap();
    run(&second, ScriptLanguage::Lua, "mixora.log('second')");
    until(&second, "second", |_, run| run.log == ["second"]);
    second.stop().unwrap();
}
