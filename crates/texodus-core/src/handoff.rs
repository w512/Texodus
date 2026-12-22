//! Pass files to the process that already owns the profile.
//! Requests are files in the profile, so access follows its permissions.
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Requests left behind by a sender that crashed must not open files much later.
const STALE: Duration = Duration::from_secs(30);

// OsString keeps names that are not valid Unicode.
#[derive(Serialize, Deserialize)]
struct Request {
    paths: Vec<OsString>,
}
pub fn inbox(root: &Path) -> PathBuf {
    root.join("inbox")
}
/// Send absolute paths and wait for the owner to accept them. An empty list only
/// activates the app. Returns false, withdrawing the request, if nobody answers.
pub fn send(root: &Path, paths: &[PathBuf], timeout: Duration) -> io::Result<bool> {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let file = inbox(root).join(format!("{time:032}-{}.json", std::process::id()));
    let request = Request {
        paths: paths.iter().map(|p| p.clone().into_os_string()).collect(),
    };
    crate::settings::store_json(&request, &file)?;
    let start = Instant::now();
    while file.try_exists()? {
        if start.elapsed() >= timeout {
            // Only one side can remove the file, so a request is never both
            // reported as failed and opened.
            return match fs::remove_file(&file) {
                Ok(()) => Ok(false),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
                Err(e) => Err(e),
            };
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(true)
}
/// Accept pending requests, oldest first.
pub fn receive(root: &Path) -> io::Result<Vec<Vec<PathBuf>>> {
    let mut files = vec![];
    for entry in fs::read_dir(inbox(root))? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "json") {
            files.push(path);
        }
    }
    files.sort();
    let mut requests = vec![];
    for file in files {
        let Ok(bytes) = fs::read(&file) else { continue };
        let stale = file
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().unwrap_or_default() > STALE);
        // Removal is the acknowledgement. Failure means the sender withdrew.
        if fs::remove_file(&file).is_err() || stale {
            continue;
        }
        if let Ok(request) = serde_json::from_slice::<Request>(&bytes) {
            requests.push(request.paths.into_iter().map(PathBuf::from).collect());
        }
    }
    Ok(requests)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delivers_paths_once_and_in_order() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(inbox(root.path())).unwrap();
        let first = vec![PathBuf::from("/tmp/Пример 1.md")];
        std::thread::scope(|s| {
            let sender = s.spawn(|| {
                let sent = send(root.path(), &first, Duration::from_secs(20)).unwrap();
                sent && send(root.path(), &[], Duration::from_secs(20)).unwrap()
            });
            let mut got = vec![];
            let start = Instant::now();
            while got.len() < 2 && start.elapsed() < Duration::from_secs(20) {
                got.extend(receive(root.path()).unwrap());
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(got, [first.clone(), vec![]]);
            assert!(sender.join().unwrap());
        });
        assert!(receive(root.path()).unwrap().is_empty());
    }
    #[test]
    fn withdraws_unanswered_and_drops_stale_or_damaged_requests() {
        let root = tempfile::tempdir().unwrap();
        let dir = inbox(root.path());
        assert!(!send(root.path(), &["/a.md".into()], Duration::from_millis(30)).unwrap());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        let old = dir.join("1.json");
        fs::write(&old, r#"{"paths":[]}"#).unwrap();
        fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(SystemTime::now() - STALE * 2)
            .unwrap();
        fs::write(dir.join("2.json"), "damaged").unwrap();
        fs::write(dir.join("partial.tmp"), "{").unwrap();
        assert!(receive(root.path()).unwrap().is_empty());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    }
}
