//! Files opened by later launches arrive through the profile's inbox.
use notify::{RecursiveMode, Watcher};
use std::{
    io,
    path::{Path, PathBuf},
    sync::mpsc,
};
use texodus_core::handoff;

/// Call while holding the profile lock. The initial scan covers requests made
/// before the watcher was ready.
pub(super) fn listen(root: &Path, out: async_channel::Sender<Vec<PathBuf>>) -> io::Result<()> {
    let inbox = handoff::inbox(root);
    std::fs::create_dir_all(&inbox)?;
    let root = root.to_owned();
    let (tx, rx) = mpsc::channel();
    let events = tx.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if event.is_ok_and(|e| e.need_rescan() || !e.kind.is_access()) {
            _ = events.send(());
        }
    })
    .map_err(io::Error::other)?;
    watcher
        .watch(&inbox, RecursiveMode::NonRecursive)
        .map_err(io::Error::other)?;
    _ = tx.send(());
    std::thread::Builder::new()
        .name("open-requests".into())
        .spawn(move || {
            let _watcher = watcher;
            while rx.recv().is_ok() {
                match handoff::receive(&root) {
                    Ok(requests) => {
                        for paths in requests {
                            if out.try_send(paths).is_err() {
                                return;
                            }
                        }
                    }
                    Err(e) => eprintln!("Cannot read open requests · {e}"),
                }
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn running_instance_receives_later_launches() {
        let root = std::env::temp_dir().join(format!("texodus-instance-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let (tx, rx) = async_channel::unbounded();
        listen(&root, tx).unwrap();
        for paths in [vec![PathBuf::from("/tmp/a.md")], vec![]] {
            assert!(handoff::send(&root, &paths, Duration::from_secs(10)).unwrap());
            assert_eq!(rx.recv_blocking().unwrap(), paths);
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
