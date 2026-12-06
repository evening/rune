//! AppKit's last advertised operation, fenced against queued runtime feedback.
use crate::{DragOperation, DragOperations, Mods};

#[derive(Clone, Copy)]
struct Answer {
    operation: Option<DragOperation>,
    rect: Option<[f32; 4]>,
    at: (f32, f32),
}
impl Answer {
    fn covers(self, at: (f32, f32)) -> bool {
        self.rect.map_or(self.at == at, |[x0, y0, x1, y1]| at.0 >= x0 && at.0 < x1 && at.1 >= y0 && at.1 < y1)
    }
}
#[derive(Clone, Copy)]
struct Dispatch { sequence: u64, mask: usize, allowed: DragOperations, mods: Mods }
#[derive(Clone, Copy, Default)]
enum Phase {
    #[default]
    Idle,
    Hover {
        mask: usize, allowed: DragOperations, mods: Mods, at: (f32, f32),
        latest: u64, dispatched: Option<Dispatch>, answer: Option<Answer>, advertised: usize,
    },
}
#[derive(Clone, Copy, Default)]
pub(super) struct Negotiation { sequence: u64, phase: Phase }
impl Negotiation {
    pub(super) fn reset(&mut self) { self.phase = Phase::Idle; }
    pub(super) fn update(&mut self, mask: usize, flags: usize, files_only: bool, at: (f32, f32)) {
        let allowed = if files_only { operations(mask) } else { operations(mask).intersection(DragOperations::COPY) };
        let mods = modifiers(flags);
        let (answer, dispatched, latest) = match self.phase {
            Phase::Hover { mask: old_mask, mods: old_mods, allowed: old_allowed, at: old_at, answer, dispatched, latest, .. } => {
                let unchanged = old_mask == mask && old_mods == mods && old_allowed == allowed;
                (answer.filter(|answer| unchanged && answer.covers(at)), dispatched, (unchanged && old_at == at).then_some(latest))
            }
            Phase::Idle => (None, None, None),
        };
        let latest = latest.unwrap_or_else(|| { self.sequence += 1; self.sequence });
        let advertised = native_for(answer.and_then(|a| a.operation), mask);
        self.phase = Phase::Hover { mask, allowed, mods, at, latest, dispatched, answer, advertised };
    }
    pub(super) fn dispatched(&mut self) {
        if let Phase::Hover { latest, mask, allowed, mods, dispatched, .. } = &mut self.phase {
            *dispatched = Some(Dispatch { sequence: *latest, mask: *mask, allowed: *allowed, mods: *mods });
        }
    }
    pub(super) fn feedback(&mut self, feedback: Option<&crate::el::DropFeedback>, rect: Option<[f32; 4]>) {
        if let Phase::Hover { mask, allowed, mods, at, latest, dispatched, answer, .. } = &mut self.phase {
            let Some(dispatched) = *dispatched else { return };
            let same_context = dispatched.mask == *mask && dispatched.allowed == *allowed && dispatched.mods == *mods;
            let covers = rect.is_some_and(|[x0, y0, x1, y1]| at.0 >= x0 && at.0 < x1 && at.1 >= y0 && at.1 < y1);
            if !same_context || (dispatched.sequence != *latest && !covers) { return; }
            let operation = feedback.and_then(|fb| fb.clone().constrain(*allowed).resolved_operation(*mods))
                .filter(|&op| native_for(Some(op), *mask) != 0);
            *answer = Some(Answer { operation, rect, at: *at });
        }
    }
    pub(super) fn input(self) -> (DragOperations, Mods) {
        match self.phase { Phase::Idle => (DragOperations::NONE, Mods::default()), Phase::Hover { allowed, mods, .. } => (allowed, mods) }
    }
    pub(super) fn native(self) -> usize {
        match self.phase { Phase::Idle => 0, Phase::Hover { advertised, .. } => advertised }
    }
    pub(super) fn accept(self, at: (f32, f32), mask: usize, flags: usize) -> Option<(DragOperations, Mods, DragOperation)> {
        let Phase::Hover { mask: previous, allowed, mods, answer: Some(answer), advertised, .. } = self.phase else { return None };
        if mask != previous || mods != modifiers(flags) || !answer.covers(at) { return None; }
        let op = answer.operation?;
        let native = native_for(Some(op), mask);
        (native != 0 && native == advertised).then_some((allowed, mods, op))
    }
}
fn native_for(operation: Option<DragOperation>, mask: usize) -> usize {
    match operation {
        Some(DragOperation::Copy) if mask & 1 != 0 => 1,
        Some(DragOperation::Copy) if mask & 4 != 0 => 4,
        Some(DragOperation::Move) if mask & 16 != 0 => 16,
        Some(DragOperation::Link) if mask & 2 != 0 => 2,
        _ => 0,
    }
}
fn operations(mask: usize) -> DragOperations {
    let mut allowed = DragOperations::NONE;
    if mask & (1 | 4) != 0 { allowed = allowed.with(DragOperation::Copy); }
    if mask & 16 != 0 { allowed = allowed.with(DragOperation::Move); }
    if mask & 2 != 0 { allowed = allowed.with(DragOperation::Link); }
    allowed
}
fn modifiers(flags: usize) -> Mods {
    Mods { shift: flags & (1 << 17) != 0, ctrl: flags & (1 << 18) != 0, alt: flags & (1 << 19) != 0,
        cmd: flags & (1 << 20) != 0, logo: flags & (1 << 20) != 0 }
}
#[cfg(test)]
#[path = "negotiation_tests.rs"]
mod tests;
