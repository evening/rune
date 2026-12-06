//! AppKit drag destination callbacks.
use super::*;

/// A drag entered or moved: Enter when it starts to be taken, then Move.
unsafe fn update(this: &AnyObject, info: &AnyObject) -> usize {
    autoreleasepool(|_| {
        // SAFETY: called on the main thread from AppKit drag destination callbacks; `this` is this
        // subclassed `NSView`, `info` is a live `NSDraggingInfo`, and the selectors match `NSDraggingInfo`.
        unsafe {
            let key = key(this);
            let mask: usize = msg_send![info, draggingSourceOperationMask];
            let op = operation(mask);
            let at = location(view(this), info);
            let (is_over, is_text, text_accepted) = drag_state(key);
            if op == 0 {
                if is_over { push(key, FileStep::Leave); }
                return 0;
            }
            if is_over {
                push(key, FileStep::Move(at));
                return if is_text && text_accepted == Some(false) { 0 } else { op };
            }
            let pb = pasteboard(info);
            let paths: Vec<PathBuf> = items(&pb).iter().map(|(_, item)| item.hover_path()).collect();
            if !paths.is_empty() {
                push(key, FileStep::Enter(paths, Some(at)));
                return op;
            }
            if has_text_item(&pb) {
                push(key, FileStep::EnterTextWith {
                    at,
                    mods: crate::Mods::default(),
                    allowed: crate::DragOperations::COPY,
                    operation: None,
                });
                return op;
            }
            0
        }
    })
}

pub(super) unsafe extern "C" fn entered(this: &AnyObject, _: Sel, info: &AnyObject) -> usize {
    // SAFETY: AppKit invokes `-draggingEntered:` on the main thread with this subclassed `NSView` and a live `NSDraggingInfo`.
    contained(0, || unsafe { update(this, info) })
}

pub(super) unsafe extern "C" fn updated(this: &AnyObject, _: Sel, info: &AnyObject) -> usize {
    // SAFETY: AppKit invokes `-draggingUpdated:` on the main thread with this subclassed `NSView` and a live `NSDraggingInfo`.
    contained(0, || unsafe { update(this, info) })
}

pub(super) unsafe extern "C" fn exited(this: &AnyObject, _: Sel, _info: *mut AnyObject) {
    contained((), || if over(key(this)) { push(key(this), FileStep::Leave); });
}

pub(super) unsafe extern "C" fn prepare(this: &AnyObject, _: Sel, _info: &AnyObject) -> Bool {
    contained(Bool::NO, || {
        let (is_over, is_text, text_accepted) = drag_state(key(this));
        Bool::new(is_over && !(is_text && text_accepted == Some(false)))
    })
}

/// The drop: files at once, image data copied synchronously from the live pasteboard and written
/// off the UI thread, and file promises once their sources have written them, all in one
/// `FileStep::Drop`.
pub(super) unsafe extern "C" fn perform(this: &AnyObject, _: Sel, info: &AnyObject) -> Bool {
    // SAFETY: AppKit invokes `-performDragOperation:` on the main thread with this subclassed
    // `NSView` and a live `NSDraggingInfo`.
    contained(Bool::NO, || unsafe { perform_drop(this, info) })
}

unsafe fn perform_drop(this: &AnyObject, info: &AnyObject) -> Bool {
    let key = key(this);
    autoreleasepool(|_| {
        // SAFETY: AppKit invokes `-performDragOperation:` on the main thread with this subclassed
        // `NSView` and a live `NSDraggingInfo`.
        unsafe {
            let at = location(view(this), info);
            let pb = pasteboard(info);
            let items = items(&pb);
            let mut entries = Vec::with_capacity(items.len());
            let mut has_images = false;
            let mut promised = false;
            for (item, found) in &items {
                match found {
                    Item::File(path) => entries.push(StagedEntry::File(path.clone())),
                    Item::Image(kind, ext) => {
                        if let Some(staged) = stage_image(item, kind, ext) {
                            entries.push(StagedEntry::Image(staged));
                            has_images = true;
                        }
                    }
                    Item::Promise(_) => promised = true,
                }
            }
            if promised && let Some(tok) = token(key) {
                match receive(key, tok, &pb, entries, has_images, at) {
                    Ok(()) => {
                        clear_over(key);
                        return Bool::YES;
                    }
                    Err(returned) => entries = returned,
                }
            }
            if has_images {
                let fallback_files = plain_file_paths(&entries);
                if let Some(tok) = token(key) && spawn_image_drop(key, tok, entries, at) {
                    clear_over(key);
                    return Bool::YES;
                }
                if !fallback_files.is_empty() {
                    push(key, FileStep::Drop(fallback_files, Some(at)));
                    return Bool::YES;
                }
                push(key, FileStep::Leave);
                return Bool::NO;
            }
            let paths = plain_file_paths(&entries);
            if paths.is_empty() {
                if drag_state(key).2 != Some(false) && let Some(text) = text_from_pasteboard(&pb) {
                    push(key, FileStep::DropTextWith {
                        text,
                        at,
                        mods: crate::Mods::default(),
                        allowed: crate::DragOperations::COPY,
                        operation: Some(crate::DragOperation::Copy),
                    });
                    return Bool::YES;
                }
                push(key, FileStep::Leave);
                return Bool::NO;
            }
            push(key, FileStep::Drop(paths, Some(at)));
            Bool::YES
        }
    })
}

