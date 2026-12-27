use std::path::Path;

use mixora_control::{Access, Desk};
use mixora_core::Action;
use serde_json::{Value, json};

mod common;
use common::get;

#[tokio::test(flavor = "multi_thread")]
async fn plugins_are_listed_and_their_parts_are_ordinary_actions() {
    let Some((engine, _)) = common::start().await else {
        return;
    };
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("api-plugins");
    let _ = std::fs::remove_dir_all(&folder);
    for (name, manifest) in [
        (
            "good",
            json!({
                "mixora_plugin": 1, "id": "good", "name": "Good", "version": "1.0",
                "inputs": [{"name": "Red", "source": {"type": "color", "color": [255, 0, 0, 255]}}],
            }),
        ),
        ("bad", json!({"mixora_plugin": 1})),
    ] {
        std::fs::create_dir_all(folder.join(name)).unwrap();
        std::fs::write(folder.join(name).join("plugin.json"), manifest.to_string()).unwrap();
    }

    let desk = Desk::new(engine.controller(), Access::default())
        .unwrap()
        .plugins_in(folder);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = desk.router();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    // The folder stays the same when another show is opened.
    for _ in 0..2 {
        let (status, _, body) = get(addr, "/api/v1/plugins").await;
        assert_eq!(status, 200);
        let reply: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(reply["type"], "plugins", "{reply}");
        assert_eq!(reply["plugins"][0]["name"], "Good", "{reply}");
        assert_eq!(reply["broken"][0]["folder"], "bad");
        assert_ne!(reply["broken"][0]["error"].as_str().unwrap(), "");

        let mut action = reply["plugins"][0]["inputs"][0].clone();
        action["action"] = json!("add_input");
        let action: Action = serde_json::from_value(action).unwrap();
        engine.controller().apply(action).unwrap();
        desk.switch_show(engine.controller()).unwrap();
    }
    assert_eq!(engine.controller().show().unwrap().inputs().len(), 2);
}
