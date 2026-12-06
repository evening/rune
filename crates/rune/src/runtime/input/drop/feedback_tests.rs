use super::*;
use crate::{Cx, El, Env, Runtime, el};
fn view(_: &(), _: &mut Cx<()>) -> El {
    el().key("outer").size(200., 200.).on_press(|_: &mut ()| {}).on_drop_files(|_: &mut (), _, _| {})
        .child(el().key("inner").size(80., 80.).on_press(|_: &mut ()| {}).on_drop_files(|_: &mut (), _, _| {}))
}
#[test]
fn feedback_region_excludes_nested_targets_and_pending_events() {
    let mut rt = Runtime::new((), view, (200., 200.), Env::default());
    rt.frame(0.);
    rt.drag_files(vec![PathBuf::from("example.txt")], Some((150., 150.)));
    assert!(!rt.core().drop_feedback_ready());
    rt.frame(0.);
    assert!(rt.core().drop_feedback_ready());
    let rect = rt.core().drop_feedback_rect().unwrap();
    assert!(contains(rect, (150., 150.)));
    assert!(!contains(rect, (40., 40.)));
    assert!(!rt.core_mut().drag_files_to(Some((151., 151.))));
    assert!(rt.core().drop_feedback_ready(), "a stateless same-target move needs no redraw");
    assert!(!rt.core_mut().drag_files_to(Some((40., 150.))));
    assert!(rt.core().drop_feedback_ready());
    assert!(contains(rt.core().drop_feedback_rect().unwrap(), (40., 150.)));
    rt.core_mut().drag_files_to(Some((40., 40.)));
    assert!(!rt.core().drop_feedback_ready());
    rt.frame(0.);
    let rect = rt.core().drop_feedback_rect().unwrap();
    assert!(contains(rect, (40., 40.)));
    assert!(!contains(rect, (150., 150.)));
}
#[test]
fn feedback_region_never_contains_an_occluder_or_crosses_its_target() {
    let target = [0., 0., 200., 200.];
    let obstacle = [60., 40., 130., 150.];
    for p in [(20., 100.), (100., 20.), (150., 100.), (100., 180.)] {
        let rect = keep_point_side(target, obstacle, p).unwrap();
        assert!(contains(rect, p));
        assert!(rect[0] >= target[0] && rect[1] >= target[1] && rect[2] <= target[2] && rect[3] <= target[3]);
        assert!(rect[2] <= obstacle[0] || rect[0] >= obstacle[2] || rect[3] <= obstacle[1] || rect[1] >= obstacle[3]);
    }
    assert_eq!(keep_point_side(target, obstacle, (100., 100.)), None);
}
