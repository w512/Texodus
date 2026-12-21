//! All Sparkle entry points are called on the AppKit thread.
use super::*;

unsafe extern "C" {
    fn texodus_update_start(quit: extern "C" fn()) -> i32;
    fn texodus_update_check();
    fn texodus_update_automatic() -> i32;
    fn texodus_update_set_automatic(enabled: i32);
    fn texodus_update_finish(proceed: i32);
}

static READY: std::sync::OnceLock<()> = std::sync::OnceLock::new();

pub(super) fn ready() -> bool {
    READY.get().is_some()
}

static REQUEST: std::sync::OnceLock<async_channel::Sender<()>> = std::sync::OnceLock::new();

extern "C" fn request_quit() {
    if let Some(tx) = REQUEST.get() {
        let _ = tx.try_send(());
    }
}

pub(super) fn start(cx: &mut App) -> Option<String> {
    let (tx, rx) = async_channel::bounded(1);
    REQUEST.set(tx).ok()?;
    // The callback has static lifetime and queues work outside the AppKit callback.
    match unsafe { texodus_update_start(request_quit) } {
        1 => {}
        0 => return None,
        _ => return Some("Could not start the update service.".into()),
    }
    let _ = READY.set(());
    cx.spawn(async move |cx| {
        while rx.recv().await.is_ok() {
            cx.update(windows::quit_for_update);
        }
    })
    .detach();
    None
}

pub(super) fn check() {
    unsafe { texodus_update_check() }
}

pub(super) fn automatic() -> bool {
    unsafe { texodus_update_automatic() != 0 }
}

pub(super) fn set_automatic(enabled: bool) {
    unsafe { texodus_update_set_automatic(enabled.into()) }
}

pub(super) fn finish(proceed: bool) {
    unsafe { texodus_update_finish(proceed.into()) }
}
