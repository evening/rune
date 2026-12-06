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
            let flags: usize = msg_send![class!(NSEvent), modifierFlags];
            let (is_over, _) = drag_state(key);
            let pb = (!is_over).then(|| pasteboard(info));
            let items = pb.as_ref().map(|pb| items(pb)).unwrap_or_default();
            let files_only = if is_over {
                DESTS.with(|d| d.borrow().get(&key).is_some_and(|dest| dest.files_only))
            } else { !items.is_empty() && items.iter().all(|(_, item)| matches!(item, Item::File(_))) };
            let at = location(view(this), info);
            let (allowed, mods, op) = DESTS.with(|d| {
                let mut d = d.borrow_mut();
                let Some(dest) = d.get_mut(&key) else { return (crate::DragOperations::NONE, crate::Mods::default(), 0) };
                dest.files_only = files_only;
                dest.negotiation.update(mask, flags, files_only, at);
                let (allowed, mods) = dest.negotiation.input();
                (allowed, mods, dest.negotiation.native())
            });
            if allowed.is_empty() {
                push(key, FileStep::Leave);
                return 0;
            }
            if is_over {
                push(key, FileStep::MoveWith { at, mods, allowed, operation: None });
                return op;
            }
            let paths: Vec<PathBuf> = items.iter().map(|(_, item)| item.hover_path()).collect();
            if !paths.is_empty() {
                push(key, FileStep::EnterWith { paths, at, mods, allowed, operation: None });
                return op;
            }
            if pb.as_ref().is_some_and(|pb| has_text_item(pb)) {
                push(key, FileStep::EnterTextWith {
                    at,
                    mods,
                    allowed,
                    operation: None,
                });
                return op;
            }
            push(key, FileStep::Leave);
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

unsafe fn accepted(this: &AnyObject, info: &AnyObject) -> Option<(crate::DragOperations, crate::Mods, crate::DragOperation)> {
    // SAFETY: AppKit invokes these callbacks with live NSView/NSDraggingInfo objects.
    unsafe {
        let at = location(view(this), info);
        let mask: usize = msg_send![info, draggingSourceOperationMask];
        let flags: usize = msg_send![class!(NSEvent), modifierFlags];
        DESTS.with(|d| d.borrow().get(&key(this)).and_then(|dest| dest.negotiation.accept(at, mask, flags)))
    }
}
pub(super) unsafe extern "C" fn prepare(this: &AnyObject, _: Sel, info: &AnyObject) -> Bool {
    // SAFETY: AppKit's live destination callback on the main thread.
    contained(Bool::NO, || Bool::new(unsafe { accepted(this, info) }.is_some()))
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
            let Some((allowed, mods, operation)) = accepted(this, info) else { push(key, FileStep::Leave); return Bool::NO; };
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
                if let Some(text) = text_from_pasteboard(&pb) {
                    push(key, FileStep::DropTextWith {
                        text,
                        at,
                        mods,
                        allowed,
                        operation: Some(operation),
                    });
                    return Bool::YES;
                }
                push(key, FileStep::Leave);
                return Bool::NO;
            }
            push(key, FileStep::DropWith { paths, at, mods, allowed, operation: Some(operation) });
            Bool::YES
        }
    })
}

