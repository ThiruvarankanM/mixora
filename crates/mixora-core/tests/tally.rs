use mixora_core::{
    Action, InputId, InputLayer, InputSource, Rgba, Show, Tallies, Tally, Transform,
    TransitionKind, VideoFormat,
};

const A: InputId = InputId(1);
const B: InputId = InputId(2);
const C: InputId = InputId(3);
const D: InputId = InputId(4);

fn show() -> Show {
    let mut show = Show::new(VideoFormat::default()).unwrap();
    for name in ["A", "B", "C", "D"] {
        let source = InputSource::Color { color: Rgba::BLACK };
        let name = name.into();
        show.apply(Action::AddInput { name, source }).unwrap();
    }
    show.apply(Action::SetProgram { input: A }).unwrap();
    show.apply(Action::SetPreview { input: B }).unwrap();
    show
}

fn lit(program: &[InputId], preview: &[InputId]) -> Tallies {
    Tallies {
        program: program.into(),
        preview: preview.into(),
    }
}

#[test]
fn program_and_preview_are_lit() {
    let tallies = show().tallies();
    assert_eq!(tallies, lit(&[A], &[B]));
    assert_eq!(tallies.of(A), Some(Tally::Program));
    assert_eq!(tallies.of(B), Some(Tally::Preview));
    assert_eq!(tallies.of(C), None);
}

#[test]
fn inputs_inside_others_and_on_overlays_are_lit() {
    let mut show = show();
    let layer = InputLayer {
        input: C,
        transform: Transform::default(),
    };
    let layers = vec![layer];
    let input = B;
    show.apply(Action::SetLayers { input, layers }).unwrap();
    assert_eq!(show.tallies(), lit(&[A], &[B, C]));

    let input = Some(C);
    show.apply(Action::SetOverlay { channel: 1, input })
        .unwrap();
    assert_eq!(show.tallies(), lit(&[A, C], &[B]));

    show.apply(Action::Cut).unwrap();
    assert_eq!(show.tallies(), lit(&[B, C], &[A]));
}

#[test]
fn both_sides_of_a_transition_are_on_air() {
    let mut show = show();
    show.apply(Action::SetPreview { input: D }).unwrap();
    let (kind, position) = (TransitionKind::Fade, 0.5);
    show.apply(Action::SetTransitionPosition { kind, position })
        .unwrap();
    assert_eq!(show.tallies().program, [A, D]);
}
