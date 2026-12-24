use mixora_core::{
    Action, ActionError, Event, InputId, PtzCamera, PtzCommand, PtzMove, PtzProtocol, Show,
    Template, VideoFormat,
};

const CAMERA: InputId = InputId(1);

fn camera(address: &str, protocol: PtzProtocol) -> PtzCamera {
    let address = address.into();
    PtzCamera { address, protocol }
}

fn show() -> Show {
    let mut show = Show::new(VideoFormat::default()).unwrap();
    let template = Template::Basic;
    show.apply(Action::UseTemplate { template }).unwrap();
    show
}

fn set(address: &str) -> Action {
    Action::SetPtz {
        input: CAMERA,
        camera: Some(camera(address, PtzProtocol::ViscaIp)),
    }
}

fn command(command: PtzCommand) -> Action {
    let input = CAMERA;
    Action::Ptz { input, command }
}

#[test]
fn addresses_may_leave_out_the_port() {
    let target = |address, protocol| {
        let camera = camera(address, protocol);
        camera.target().map(|(host, port)| (host.to_owned(), port))
    };
    for (address, protocol, host, port) in [
        ("192.168.1.50", PtzProtocol::ViscaIp, "192.168.1.50", 52381),
        (" cam-1.local ", PtzProtocol::ViscaUdp, "cam-1.local", 1259),
        ("10.0.0.2", PtzProtocol::ViscaTcp, "10.0.0.2", 5678),
        ("10.0.0.2:1500", PtzProtocol::ViscaTcp, "10.0.0.2", 1500),
        ("fe80::1", PtzProtocol::ViscaIp, "fe80::1", 52381),
        ("[fe80::1]", PtzProtocol::ViscaIp, "fe80::1", 52381),
        ("[fe80::1]:99", PtzProtocol::ViscaIp, "fe80::1", 99),
    ] {
        assert_eq!(target(address, protocol), Some((host.into(), port)));
    }
    for wrong in [
        "",
        " ",
        ":80",
        "cam:",
        "cam:0",
        "cam:70000",
        "http://cam",
        "a b",
        "[::1",
    ] {
        assert_eq!(target(wrong, PtzProtocol::ViscaIp), None, "{wrong}");
    }
}

#[test]
fn a_camera_is_saved_with_the_show() {
    let mut show = show();
    assert!(!show.to_show_file().contains("ptz"));
    let events = show.apply(set("10.0.0.2")).unwrap();
    assert!(matches!(events[..], [Event::PtzChanged { .. }]));
    assert_eq!(show.apply(set("10.0.0.2")).unwrap(), []);
    let error = Err(ActionError::InvalidPtzAddress);
    assert_eq!(show.apply(set("http://cam")), error);

    let text = show.to_show_file();
    let saved = Show::from_show_file(&text).unwrap();
    assert_eq!(
        saved.input(CAMERA).unwrap().ptz,
        Some(camera("10.0.0.2", PtzProtocol::ViscaIp))
    );
    assert!(Show::from_show_file(&text.replace("10.0.0.2", "")).is_err());
}

#[test]
fn only_sensible_commands_reach_a_camera() {
    let mut show = show();
    let home = command(PtzCommand::Home);
    let error = Err(ActionError::NoPtz(CAMERA));
    assert_eq!(show.apply(home.clone()), error);
    show.apply(set("10.0.0.2")).unwrap();
    let before = show.clone();
    let requested = Event::PtzRequested {
        input: CAMERA,
        command: PtzCommand::Home,
    };
    assert_eq!(show.apply(home).unwrap(), [requested]);
    for wrong in [
        PtzCommand::RecallPreset(0),
        PtzCommand::SavePreset(0),
        PtzCommand::Move(PtzMove {
            pan: 1.1,
            ..PtzMove::default()
        }),
        PtzCommand::Move(PtzMove {
            zoom: f32::NAN,
            ..PtzMove::default()
        }),
    ] {
        let error = Err(ActionError::InvalidPtzCommand);
        assert_eq!(show.apply(command(wrong)), error);
    }
    assert_eq!(show, before);
}

#[test]
fn commands_are_short_json() {
    for (json, expected) in [
        (r#""home""#, PtzCommand::Home),
        (r#"{"recall_preset":3}"#, PtzCommand::RecallPreset(3)),
        (r#"{"move":{}}"#, PtzCommand::Move(PtzMove::default())),
    ] {
        let read: PtzCommand = serde_json::from_str(json).unwrap();
        assert_eq!(read, expected);
    }
}
