use super::*;
use crate::el::DropFeedback;
const AT: (f32, f32) = (10., 20.);
const RECT: Option<[f32; 4]> = Some([0., 0., 100., 100.]);
fn confirm(state: &mut Negotiation, mask: usize, flags: usize, feedback: &DropFeedback) {
    state.dispatched();
    state.feedback(Some(feedback), RECT);
    state.update(mask, flags, true, AT);
}
#[test]
fn operation_is_committed_only_after_appkit_has_been_told() {
    let mut s = Negotiation::default();
    s.update(17, 0, true, AT);
    assert_eq!(s.native(), 0);
    s.dispatched();
    s.feedback(Some(&DropFeedback::move_files()), RECT);
    assert!(s.accept(AT, 17, 0).is_none());
    s.update(17, 0, true, AT);
    assert_eq!(s.native(), 16);
    assert_eq!(s.accept((11., 20.5), 17, 0).unwrap().2, DragOperation::Move);
}
#[test]
fn movement_inside_confirmed_target_preserves_move_without_new_frame() {
    let mut s = Negotiation::default();
    s.update(17, 0, true, AT);
    confirm(&mut s, 17, 0, &DropFeedback::move_files());
    s.update(17, 0, true, (12., 21.));
    assert_eq!(s.native(), 16);
    assert!(s.accept((12.5, 21.), 17, 0).is_some());
    s.update(17, 0, true, (101., 21.));
    assert_eq!(s.native(), 0);
    assert!(s.accept((101., 21.), 17, 0).is_none());
}
#[test]
fn feedback_for_an_older_dispatch_cannot_confirm_a_new_position() {
    let mut s = Negotiation::default();
    s.update(17, 0, true, AT);
    s.dispatched();
    s.update(17, 0, true, (120., 20.));
    s.feedback(Some(&DropFeedback::move_files()), RECT);
    assert_eq!(s.native(), 0);
    assert!(s.accept((120., 20.), 17, 0).is_none());
}
#[test]
fn modifiers_and_source_mask_changes_require_a_new_answer() {
    let mut s = Negotiation::default();
    s.update(17, 0, true, AT);
    confirm(&mut s, 17, 0, &DropFeedback::move_files());
    assert!(s.accept(AT, 17, 1 << 19).is_none());
    assert!(s.accept(AT, 1, 0).is_none());
    s.update(17, 1 << 19, true, AT);
    confirm(&mut s, 17, 1 << 19, &DropFeedback::copy());
    assert_eq!(s.native(), 1);
    assert_eq!(s.accept(AT, 17, 1 << 19).unwrap().2, DragOperation::Copy);
}
#[test]
fn generic_only_source_never_receives_an_unsupported_native_bit() {
    for mask in [1, 4, 5] {
        let mut s = Negotiation::default();
        s.update(mask, 1 << 20, true, AT);
        confirm(&mut s, mask, 1 << 20, &DropFeedback::copy());
        assert_ne!(s.native(), 0);
        assert_eq!(s.native() & !mask, 0);
    }
}
#[test]
fn promises_refusals_and_ask_never_advertise_a_move() {
    let mut s = Negotiation::default();
    s.update(17, 0, false, AT);
    s.dispatched();
    s.feedback(Some(&DropFeedback::move_files()), RECT);
    s.update(17, 0, false, AT);
    assert_eq!(s.native(), 0);
    assert!(s.accept(AT, 17, 0).is_none());
    for feedback in [DropFeedback::none(), DropFeedback::ask()] {
        s.dispatched();
        s.feedback(Some(&feedback), RECT);
        s.update(17, 0, false, AT);
        assert_eq!(s.native(), 0);
        assert!(s.accept(AT, 17, 0).is_none());
    }
    s.dispatched();
    s.feedback(Some(&DropFeedback::copy()), RECT);
    s.update(17, 0, false, AT);
    assert_eq!(s.native(), 1);
}
#[test]
fn reset_rejects_feedback_until_new_session_is_dispatched() {
    let mut s = Negotiation::default();
    s.update(17, 0, true, AT);
    confirm(&mut s, 17, 0, &DropFeedback::move_files());
    s.reset();
    s.update(17, 0, true, AT);
    s.feedback(Some(&DropFeedback::move_files()), RECT);
    s.update(17, 0, true, AT);
    assert_eq!(s.native(), 0);
}

#[test]
fn fast_motion_accepts_dispatch_feedback_only_inside_its_safe_region() {
    let mut s = Negotiation::default();
    s.update(17, 0, true, AT);
    s.dispatched();
    s.update(17, 0, true, (11., 21.));
    s.feedback(Some(&DropFeedback::move_files()), RECT);
    s.update(17, 0, true, (12., 22.));
    assert_eq!(s.native(), 16);
    assert!(s.accept((12.5, 22.5), 17, 0).is_some());
    s.update(17, 1 << 19, true, (13., 23.));
    s.feedback(Some(&DropFeedback::move_files()), RECT);
    s.update(17, 1 << 19, true, (13., 23.));
    assert_eq!(s.native(), 0, "old modifier context cannot authorize a move");
}
