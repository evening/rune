//! Cross-target `FileHandle` drag/drop payload and routing (`El::on_drop_file_handles`,
//! `El::on_drop_rejected_file_handles`, and web opaque drag-over hover).
use std::path::PathBuf;
use std::rc::Rc;

use super::{DragMeta, FileEvent, RuntimeCore, clear_tx_drag, set_tx_drag};
use crate::drag_out::{DragOperation, DragOperations};
use crate::el::{DropFeedback, DropInfo, FileDragId};
use crate::runtime::{Action, AppDriver};
use crate::{FileHandle, Tx};

pub(super) fn reported_hover_op(feedback: &DropFeedback, meta: DragMeta) -> Option<DragOperation> {
    let accepted = feedback.accepted_operations();
    if accepted.is_empty() { return None; }
    meta.selected
        .filter(|&op| accepted.contains(op))
        .or_else(|| feedback.resolved_operation(meta.mods))
}

/// Payload carried by an active external drag while hovering over a window.
#[derive(Clone)]
pub(crate) enum DragPayload {
    /// Desktop / path-backed drag with known filesystem paths.
    Paths(Rc<[PathBuf]>),
    /// Web / handle drag whose filenames are hidden by the browser until `drop`.
    /// `El::on_drop_file_handles` targets optimistically accept during hover and filter on drop.
    OpaqueHandles,
    /// Plain-text drag (`El::on_drop_text`); the text itself arrives on drop.
    Text,
    /// Desktop drag carrying both local filesystem paths and plain text. Files win whenever a
    /// target accepts (or claims to reject) them; otherwise an `El::on_drop_text` target takes
    /// the drag as text.
    PathsAndText(Rc<[PathBuf]>),
}

impl DragPayload {
    pub(super) fn is_empty(&self) -> bool {
        match self {
            Self::Paths(paths) => paths.is_empty(),
            Self::OpaqueHandles | Self::Text | Self::PathsAndText(_) => false,
        }
    }

    pub(super) fn is_file_drag(&self) -> bool {
        match self {
            Self::Paths(paths) | Self::PathsAndText(paths) => !paths.is_empty(),
            Self::OpaqueHandles => true,
            Self::Text => false,
        }
    }

    pub(super) fn paths_slice(&self) -> &[PathBuf] {
        match self {
            Self::Paths(paths) | Self::PathsAndText(paths) => paths,
            Self::OpaqueHandles | Self::Text => &[],
        }
    }

    pub(super) fn tx_paths(&self) -> Option<Rc<[PathBuf]>> {
        match self {
            Self::Paths(paths) => Some(paths.clone()),
            Self::PathsAndText(paths) if !paths.is_empty() => Some(paths.clone()),
            Self::OpaqueHandles | Self::Text | Self::PathsAndText(_) => None,
        }
    }

    pub(super) fn is_opaque(&self) -> bool {
        matches!(self, Self::OpaqueHandles | Self::Text)
    }
}

/// Resolved target for a cross-target `FileHandle` drop.
pub(super) struct HandleTarget {
    pub i: usize,
    pub files: Vec<FileHandle>,
    pub rejected: Vec<FileHandle>,
}

impl RuntimeCore {
    /// An opaque handle-based file drag (such as a browser `dragenter`/`dragover` where file
    /// names are hidden until `drop`) entered the window at `at`. The innermost
    /// [`El::on_drop_file_handles`] under `at` hears `on_drop_hover(true)` next frame.
    pub fn drag_file_handles(&mut self, at: Option<(f32, f32)>) {
        self.drag_file_handles_with(at, crate::Mods::default(), DragOperations::COPY);
    }

    /// [`Self::drag_file_handles`] with explicit drag modifier keys and source-allowed operations.
    pub fn drag_file_handles_with(
        &mut self,
        at: Option<(f32, f32)>,
        mods: crate::Mods,
        allowed: DragOperations,
    ) {
        self.drag_payload_with(DragPayload::OpaqueHandles, at, mods, allowed, None);
    }

    /// Cross-target `handles` dropped at `at` (points, or `None` when the platform doesn't say).
    pub fn drop_file_handles(&mut self, handles: Vec<FileHandle>, at: Option<(f32, f32)>) {
        let meta = DragMeta::copy_default();
        self.drop_file_handles_with(handles, at, meta.mods, meta.allowed, None);
    }

    /// [`Self::drop_file_handles`] with modifier keys, source-allowed operations, and an optional
    /// host-committed [`DragOperation`].
    pub fn drop_file_handles_with(
        &mut self,
        handles: Vec<FileHandle>,
        at: Option<(f32, f32)>,
        mods: crate::Mods,
        allowed: DragOperations,
        operation: Option<DragOperation>,
    ) {
        let prev = self.pointer.file_drag.over.take();
        let id = prev.as_ref().map(|o| o.id).unwrap_or_else(|| self.pointer.file_drag.alloc_id());
        let prev_override = prev.and_then(|o| {
            let aim = o.aimed.flatten()?;
            o.tx_op_override.map(|op| (aim.0, op))
        });
        self.frame.queue.push(Action::Files(FileEvent::DropHandles {
            id,
            handles: handles.into(),
            at,
            meta: DragMeta { mods, allowed, selected: operation },
            operation,
            prev_override,
        }));
    }

    /// Whether the most recent file drop was claimed by a Rune drop target (and clears the flag).
    /// Used by the web host to fall back to focused text-field file paste only when no drop
    /// target claimed the drop.
    #[cfg_attr(not(any(test, target_arch = "wasm32")), allow(dead_code))]
    pub(crate) fn take_last_drop_claimed(&mut self) -> bool {
        std::mem::take(&mut self.pointer.file_drag.last_drop_claimed)
    }

    pub(super) fn notify_file_drag_enter(
        &mut self,
        app: &mut dyn AppDriver,
        id: FileDragId,
        payload: &DragPayload,
        meta: DragMeta,
        tx: &mut Tx,
    ) -> bool {
        if !payload.is_file_drag() {
            return self.notify_file_drag_leave(app, tx);
        }
        if self.pointer.file_drag.notified_id == Some(id) { return false; }
        let mut ran = false;
        if self.pointer.file_drag.notified_id.replace(id).is_some() && app.has_on_file_drag() {
            self.trace_event("file-drag:false");
            clear_tx_drag(tx);
            app.on_file_drag(false, tx);
            clear_tx_drag(tx);
            ran = true;
        }
        if app.has_on_file_drag() {
            self.trace_event("file-drag:true");
            set_tx_drag(tx, Some(id), None, payload.tx_paths(), meta, None);
            app.on_file_drag(true, tx);
            clear_tx_drag(tx);
            ran = true;
        }
        ran
    }

    pub(super) fn notify_file_drag_leave(&mut self, app: &mut dyn AppDriver, tx: &mut Tx) -> bool {
        if self.pointer.file_drag.notified_id.take().is_none() || !app.has_on_file_drag() { return false; }
        self.trace_event("file-drag:false");
        clear_tx_drag(tx);
        app.on_file_drag(false, tx);
        clear_tx_drag(tx);
        true
    }

    pub(super) fn cancel_pending_ask(&mut self) {
        if let Some(old_ask) = self.pointer.file_drag.pending_ask_id.take() {
            self.pointer.file_drag.pending_drop_finishes.push((old_ask, None));
        }
    }

    /// Updates modifier keys on an active hovering file drag (used on Wayland when
    /// `WindowEvent::ModifiersChanged` fires mid-drag).
    #[cfg_attr(not(any(test, all(unix, not(target_os = "macos"), not(target_os = "ios"), not(target_os = "android")))), allow(dead_code))]
    pub(crate) fn update_drag_mods(&mut self, mods: crate::Mods) -> bool {
        let Some((at, allowed, selected, prev_mods)) = self.pointer.file_drag.over.as_ref().map(|o| (o.at, o.meta.allowed, o.meta.selected, o.meta.mods)) else {
            return false;
        };
        if prev_mods == mods { return false; }
        self.drag_files_to_with_selected(at, mods, allowed, selected)
    }

    /// Latches `Tx::finish_drop(id, operation)` requests against any pending `Ask` drop.
    pub(in crate::runtime) fn latch_drop_finishes(&mut self, tx: &mut Tx) {
        let finishes = tx.take_cold(|cold| &mut cold.drop_finishes);
        for (id, action) in finishes {
            if self.pointer.file_drag.pending_ask_id == Some(id) {
                self.pointer.file_drag.pending_ask_id = None;
                self.pointer.file_drag.pending_drop_finishes.push((id, action));
            }
        }
    }

    /// Whether an `Ask` drop is waiting for `Tx::finish_drop` or has a resolved finish ready for
    /// the host to forward to the OS offer.
    #[cfg_attr(not(any(test, all(unix, not(target_os = "macos"), not(target_os = "ios"), not(target_os = "android")))), allow(dead_code))]
    pub(crate) fn has_pending_drop_finish(&self) -> bool {
        self.pointer.file_drag.pending_ask_id.is_some()
            || !self.pointer.file_drag.pending_drop_finishes.is_empty()
    }

    /// Drains resolved `Tx::finish_drop` requests for the host to forward to Wayland `wl_data_offer`.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn take_drop_finishes(&mut self) -> Vec<(FileDragId, Option<DragOperation>)> {
        std::mem::take(&mut self.pointer.file_drag.pending_drop_finishes)
    }

    fn drop_handle_target_in_chain(
        &self,
        chain: &[usize],
        handles: &[FileHandle],
    ) -> Option<HandleTarget> {
        chain.iter().copied().find_map(|i| {
            let drop = self.tree.nodes[i].handlers.drop.as_ref()?;
            if !drop.takes_handle_drop() && !drop.claims_rejects_handles() {
                return None;
            }
            let (files, rejected) = drop.split_handles(handles);
            (!files.is_empty() || (!rejected.is_empty() && drop.claims_rejects_handles()))
                .then_some(HandleTarget { i, files, rejected })
        })
    }

    fn evaluate_handle_feedback(
        &self,
        states: crate::states::StatesRef<'_>,
        target: Option<&HandleTarget>,
        id: FileDragId,
        at: Option<(f32, f32)>,
        meta: DragMeta,
    ) -> DropFeedback {
        let Some(t) = target else { return DropFeedback::none() };
        let Some(drop) = self.tree.nodes[t.i].handlers.drop.as_deref() else { return DropFeedback::none() };
        if let Some(f) = &drop.feedback {
            let point = self.drop_point(&self.tree.nodes[t.i].path, at);
            let info = DropInfo { id, paths: &[], point, mods: meta.mods, allowed: meta.allowed };
            return f(states, &info).constrain(meta.allowed);
        }
        let accepts_drop = !t.files.is_empty() || (!t.rejected.is_empty() && drop.on_reject_handles.is_some());
        let op = (accepts_drop && meta.allowed.contains(DragOperation::Copy)).then_some(DragOperation::Copy);
        DropFeedback::new(op)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn run_drop_handles(
        &mut self,
        app: &mut dyn AppDriver,
        id: FileDragId,
        handles: Rc<[FileHandle]>,
        at: Option<(f32, f32)>,
        meta: DragMeta,
        operation: Option<DragOperation>,
        prev_override: Option<(String, Option<DragOperation>)>,
        tx: &mut Tx,
    ) -> bool {
        self.cancel_pending_ask();
        let chain = self.drop_hit_chain(at);
        let target = self.drop_handle_target_in_chain(&chain, &handles);
        let base_feedback = self.evaluate_handle_feedback(app.states_ref(), target.as_ref(), id, at, meta);
        let (mut ran, _, _) = self.set_drop_hover(app, None, None, tx);
        ran |= self.set_drop_hover_within(app, Vec::new(), None, tx);
        let mut claimed = false;
        if let Some(HandleTarget { i, files, rejected }) = target
            && let Some(drop) = self.tree.nodes[i].handlers.drop.as_deref().cloned()
        {
            let path = self.tree.nodes[i].path.clone();
            let mut resolved_op = operation.or_else(|| base_feedback.resolved_operation(meta.mods));
            let mut had_override = drop.feedback.is_some();
            if operation.is_none()
                && let Some((over_path, over_op)) = prev_override
                && over_path == path
            {
                resolved_op = over_op.filter(|&o| meta.allowed.contains(o));
                had_override = true;
            }
            let refused_by_feedback = operation.is_none() && had_override && resolved_op.is_none();
            set_tx_drag(tx, Some(id), self.drop_point(&path, at), None, meta, resolved_op);
            if !files.is_empty() && !refused_by_feedback && let Some(f) = &drop.on_drop_handles {
                self.trace_event(format_args!("drop-file-handles:{}:{path}", files.len()));
                f(app.states(), &files, tx);
                ran = true;
                claimed = true;
            }
            if !rejected.is_empty() {
                if let Some(f) = &drop.on_reject_handles {
                    self.trace_event(format_args!("drop-rejected-file-handles:{}:{path}", rejected.len()));
                    f(app.states(), &rejected, tx);
                    ran = true;
                    claimed = true;
                } else if drop.claims_rejects_handles() && !refused_by_feedback {
                    claimed = true;
                }
            }
            clear_tx_drag(tx);
        }
        self.pointer.file_drag.last_drop_claimed = claimed;
        ran |= self.notify_file_drag_leave(app, tx);
        ran
    }
}

#[cfg(target_os = "macos")]
impl RuntimeCore {
    pub(crate) fn drop_feedback_ready(&self) -> bool {
        !self.files_held()
            && !self.frame.queue.iter().any(|action| matches!(action, Action::Files(_)))
            && self.pointer.file_drag.over.as_ref().is_none_or(|over| over.feedback.is_some())
    }

    /// A conservative unoccluded part of the evaluated target in window points.
    /// This lets AppKit tolerate release jitter without reusing another target's answer.
    pub(crate) fn drop_feedback_rect(&self) -> Option<[f32; 4]> {
        let over = self.pointer.file_drag.over.as_ref()?;
        let point = over.at?;
        let ((path, _), _) = self.pointer.file_drag.hovered.as_ref()?;
        let index = self.live_index(path)?;
        if self.turn_of(index).is_some() { return None; }
        let id = self.tree.nodes[index].id;
        let hits = self.hit.drop_hits();
        let (after, mut rect, seq) = hits.iter().enumerate().rev()
            .find(|(_, (node, rect, _))| *node == id && contains(*rect, point))
            .map(|(n, (_, rect, seq))| (n + 1, *rect, *seq))
            .unwrap_or((0, self.drawn_edges(index), 0));
        rect[0] = rect[0].max(0.); rect[1] = rect[1].max(0.);
        rect[2] = rect[2].min(self.viewport.0); rect[3] = rect[3].min(self.viewport.1);
        if let Some(modal) = self.modal_at_point(point.0, point.1).or_else(|| self.window_modal()) {
            let m = self.drawn_edges(modal);
            rect = [rect[0].max(m[0]), rect[1].max(m[1]), rect[2].min(m[2]), rect[3].min(m[3])];
        }
        if let Some(scope) = &self.kbd.modal_scope {
            for layer in &scope.layers {
                if let Some(host) = layer.host {
                    if !contains(self.drawn_edges(layer.index), point) {
                        rect = keep_point_side(rect, self.drawn_edges(host), point)?;
                    }
                }
            }
        }
        for &(node, obstacle, _) in &hits[after..] {
            if node != id { rect = keep_point_side(rect, self.hit_screen_rect(node, obstacle), point)?; }
        }
        for &(node, obstacle) in self.hit.hits_since(seq) {
            let Some(&child) = self.tree.node_index.get(&node) else { continue };
            if !self.tree.is_descendant(child, index) {
                rect = keep_point_side(rect, self.hit_screen_rect(node, obstacle), point)?;
            }
        }
        contains(rect, point).then(|| self.host.to_window(rect))
    }
}
#[cfg(target_os = "macos")]
fn contains([x0, y0, x1, y1]: [f32; 4], (x, y): (f32, f32)) -> bool {
    x >= x0 && x < x1 && y >= y0 && y < y1
}
#[cfg(target_os = "macos")]
fn keep_point_side(r: [f32; 4], o: [f32; 4], p: (f32, f32)) -> Option<[f32; 4]> {
    if o[0] >= r[2] || o[2] <= r[0] || o[1] >= r[3] || o[3] <= r[1] { return Some(r); }
    if contains(o, p) { return None; }
    [[r[0], r[1], r[2].min(o[0]), r[3]], [r[0].max(o[2]), r[1], r[2], r[3]],
     [r[0], r[1], r[2], r[3].min(o[1])], [r[0], r[1].max(o[3]), r[2], r[3]]]
        .into_iter().filter(|&r| contains(r, p))
        .max_by(|a, b| ((a[2]-a[0])*(a[3]-a[1])).total_cmp(&((b[2]-b[0])*(b[3]-b[1]))))
}

#[cfg(all(test, target_os = "macos"))]
#[path = "feedback_tests.rs"]
mod feedback_tests;
