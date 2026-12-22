//! Route system quit requests through the same prompts as Cmd-Q.
//! All entry points are called on the AppKit thread.
use super::*;

unsafe extern "C" {
    fn texodus_termination_install(quit: extern "C" fn()) -> i32;
    fn texodus_termination_reply(proceed: i32) -> i32;
}

static REQUEST: std::sync::OnceLock<async_channel::Sender<()>> = std::sync::OnceLock::new();

extern "C" fn request_quit() {
    if let Some(tx) = REQUEST.get() {
        let _ = tx.try_send(());
    }
}

pub(super) fn start(cx: &mut App) {
    let (tx, rx) = async_channel::unbounded();
    if REQUEST.set(tx).is_err() {
        return;
    }
    // The callback has static lifetime and queues work outside the AppKit callback.
    if unsafe { texodus_termination_install(request_quit) } == 0 {
        eprintln!("Cannot handle system quit requests");
        return;
    }
    cx.spawn(async move |cx| {
        while rx.recv().await.is_ok() {
            cx.update(|cx| {
                // Bring a possible prompt to the front.
                cx.activate(true);
                windows::quit(cx);
            });
        }
    })
    .detach();
}

/// Answer the system. Returns false if it is not waiting for an answer.
pub(super) fn reply(proceed: bool) -> bool {
    unsafe { texodus_termination_reply(proceed.into()) != 0 }
}
