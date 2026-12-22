use super::*;
use std::io;
use texodus_core::{
    files::{self, Outcome, WriteRequest},
    project_search::Hit,
};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum After {
    Stay,
    Auto,
    Close,
    Quit,
}

fn dialog() -> rfd::AsyncFileDialog {
    rfd::AsyncFileDialog::new().add_filter("Markdown and plain text", &["md", "markdown", "txt"])
}
impl Desk {
    pub(super) fn begin(&mut self, cx: &mut Context<Self>) -> bool {
        if self.busy || windows::mutating(cx) {
            self.message =
                Some("File operation in progress. Please retry when it finishes.".into());
            cx.notify();
            return false;
        }
        self.message = None;
        self.busy = true;
        windows::busy(self, cx);
        cx.notify();
        true
    }
    pub(super) fn end(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.busy = false;
        windows::busy(self, cx);
        windows::operation_ended(&self.profile.directory, cx);
        self.message = error;
        self.discard.clear();
        self.pending_images.clear();
        cx.notify()
    }
    /// Auto Save runs unasked, so it must not hide a message the user has not read.
    fn end_save(&mut self, after: After, cx: &mut Context<Self>) {
        let message = self.message.take().filter(|_| after == After::Auto);
        self.end(message, cx)
    }
    pub(super) fn open(
        &mut self,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_file(path, None, None, window, cx)
    }
    pub(super) fn reopen(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(last) = self.tabs.recently_closed().cloned() {
            self.open_file(Some(last.path.clone()), Some(last), None, w, cx);
        }
    }
    pub(super) fn open_at(
        &mut self,
        path: PathBuf,
        hit: Hit,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_file(Some(path), None, Some(hit), w, cx)
    }
    fn open_file(
        &mut self,
        path: Option<PathBuf>,
        closed: Option<texodus_core::ClosedTab>,
        hit: Option<Hit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.begin(cx) {
            return;
        }
        let origin = self.tabs.current().stamp;
        let paths = self.tabs.paths();
        cx.spawn_in(window, async move |this, cx| {
            let selected = match path {
                Some(path) => Some(path),
                None => dialog()
                    .pick_file()
                    .await
                    .map(|file| file.path().to_owned()),
            };
            let result = if let Some(path) = selected {
                Some(
                    cx.background_executor()
                        .spawn(async move {
                            let data = files::open(&path)?;
                            let mut existing = None;
                            for (id, p) in paths {
                                if files::same(&p, &data.disk.path) {
                                    existing = Some(id);
                                    break;
                                }
                            }
                            Ok::<_, io::Error>((data, existing))
                        })
                        .await,
                )
            } else {
                None
            };
            _ = this.update_in(cx, |desk, w, cx| match result {
                Some(Ok((data, id))) => {
                    if windows::route(&data.disk.path, Some(cx.entity_id()), hit.clone(), cx) {
                        desk.end(None, cx);
                        return;
                    }
                    desk.sidebar.recent.retain(|p| p != &data.disk.path);
                    desk.sidebar.recent.insert(0, data.disk.path.clone());
                    desk.sidebar.recent.truncate(40);
                    let opened = desk.tabs.loaded(origin, data, id, |s| Pane::new(s, w, cx));
                    if let Some(closed) = closed
                        && id.is_none()
                    {
                        desk.tabs.place_reopened(opened, closed);
                    }
                    desk.activate(desk.tabs.active, w, cx);
                    desk.end(None, cx);
                    if let Some(hit) = hit {
                        desk.show_match(hit, w, cx);
                    }
                }
                Some(Err(e)) => {
                    if let Some(closed) = closed {
                        desk.tabs.forget_closed(&closed.path);
                    }
                    desk.end(Some(format!("Open failed · {e}")), cx)
                }
                None => desk.end(None, cx),
            });
        })
        .detach()
    }
    pub(super) fn auto_save(&mut self, id: Id, w: &mut Window, cx: &mut Context<Self>) {
        self.busy = true;
        windows::busy(self, cx);
        self.snapshot(id, None, After::Auto, w, cx)
    }
    pub(super) fn save(&mut self, as_new: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.begin(cx) {
            self.choose(self.tabs.active, as_new, After::Stay, w, cx)
        }
    }
    pub(super) fn choose(
        &mut self,
        id: Id,
        as_new: bool,
        after: After,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.tabs.get(id) else {
            return self.end(None, cx);
        };
        if !as_new && d.disk.is_some() {
            return self.snapshot(id, None, after, w, cx);
        }
        let name = if d.disk.is_some() {
            d.title()
        } else {
            "Untitled.md".into()
        };
        cx.spawn_in(w, async move |this, cx| {
            let file = dialog().set_file_name(name).save_file().await;
            _ = this.update_in(cx, |desk, w, cx| {
                if let Some(file) = file {
                    desk.snapshot(id, Some(file.path().to_owned()), after, w, cx)
                } else {
                    desk.end(None, cx)
                }
            });
        })
        .detach()
    }
    fn snapshot(
        &mut self,
        id: Id,
        path: Option<PathBuf>,
        after: After,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.tabs.get(id) else {
            return self.end(None, cx);
        };
        if doc
            .view
            .input
            .update(cx, |s, cx| s.marked_text_range(w, cx).is_some())
        {
            return self.end(Some("Finish composing text before saving.".into()), cx);
        }
        let text = doc.view.input.read(cx).text().to_string();
        if let Some((stamp, req)) = self.tabs.prepare(id, text, path) {
            self.write(stamp, req, after, w, cx)
        } else {
            self.end(Some("Missing save destination".into()), cx)
        }
    }
    pub(super) fn write(
        &mut self,
        stamp: Stamp,
        mut req: WriteRequest,
        after: After,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // An overwrite prompt may outlive the revision the user saw.
        if !self.tabs.valid(stamp) {
            return self.end(
                Some("Document changed. Save again to confirm the latest version.".into()),
                cx,
            );
        }
        let local = req.occupied.len();
        req.occupied
            .extend(windows::other_paths(&self.profile.directory, cx));
        cx.spawn_in(w, async move |this, cx| {
            let (result, mut req) = cx
                .background_executor()
                .spawn(async move { (req.save(), req) })
                .await;

            _ = this.update_in(cx, move |desk, w, cx| match result {
                Err(e) => {
                    if let Some(d) = desk.tabs.get_mut(stamp.id) {
                        d.save_error = Some(format!(
                            "Save failed · {e}. Auto Save paused until manual save."
                        ));
                    }
                    desk.end_save(after, cx);
                }
                Ok(Outcome::Written(disk)) => {
                    let moved = desk
                        .tabs
                        .get(stamp.id)
                        .and_then(|d| d.disk.as_ref())
                        .is_none_or(|old| old.path != disk.path);
                    let saved_path = disk.path.clone();
                    let clean = desk.tabs.saved(stamp, &req.text, disk);
                    desk.sidebar.recent.retain(|p| p != &saved_path);
                    desk.sidebar.recent.insert(0, saved_path);
                    desk.sidebar.recent.truncate(40);
                    desk.persist(cx);
                    if moved {
                        if let Some(d) = desk.tabs.get_mut(stamp.id) {
                            d.view.rendered = None
                        }
                        desk.scan_folder(true, cx);
                        desk.persist(cx);
                        if stamp.id == desk.tabs.active {
                            desk.refresh(cx)
                        }
                    }
                    if !clean {
                        desk.schedule(stamp.id, w, cx)
                    }
                    if matches!(after, After::Stay | After::Auto) {
                        let images = std::mem::take(&mut desk.pending_images);
                        desk.end_save(after, cx);
                        if !images.is_empty() && stamp.id == desk.tabs.active {
                            desk.add_images(images, w, cx);
                        }
                    } else if clean {
                        desk.finish(stamp, after, w, cx)
                    } else {
                        desk.end(
                            Some("Newer edits remain unsaved. Close cancelled.".into()),
                            cx,
                        )
                    }
                }
                Ok(Outcome::Conflict { actual, .. }) if after == After::Auto => {
                    use texodus_core::sync::External;
                    if let Some(d) = desk.tabs.get_mut(stamp.id) {
                        d.external = Some(if actual.is_some() {
                            External::Changed
                        } else {
                            External::Missing
                        });
                    }
                    desk.end(None, cx);
                    desk.profile.check();
                }
                Ok(Outcome::Conflict { path, actual }) => {
                    if let Some(d) = desk.tabs.get_mut(stamp.id) {
                        d.view.timer = None;
                        if d.disk
                            .as_ref()
                            .is_some_and(|disk| disk.path == req.path && Some(disk.hash) != actual)
                        {
                            d.external = Some(texodus_core::sync::External::Changed);
                        }
                    }
                    let answer = w.prompt(
                        PromptLevel::Warning,
                        "File exists, changed or was removed",
                        Some(&path.to_string_lossy()),
                        &["Overwrite", "Save As…", "Cancel"],
                        cx,
                    );
                    cx.spawn_in(w, async move |this, cx| {
                        let answer = answer.await;
                        _ = this.update_in(cx, move |desk, w, cx| match answer {
                            Ok(0) => {
                                req.occupied.truncate(local);
                                req.path = path;
                                req.expected = actual;
                                desk.write(stamp, req, after, w, cx)
                            }
                            Ok(1) => desk.choose(stamp.id, true, after, w, cx),
                            _ => desk.end(None, cx),
                        });
                    })
                    .detach()
                }
            });
        })
        .detach()
    }
    pub(super) fn close(&mut self, quit: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.begin(cx) {
            return;
        }
        if quit {
            self.next_dirty(w, cx)
        } else {
            self.confirm(self.tabs.current().stamp, After::Close, w, cx)
        }
    }
    fn next_dirty(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self
            .tabs
            .docs
            .iter()
            .find(|d| d.unsaved() && !self.discard.contains(&d.stamp))
        {
            self.confirm(d.stamp, After::Quit, w, cx)
        } else {
            self.checkpoint = None;
            self.profile.persist(
                self.prefs,
                &self.tabs,
                self.sidebar.snapshot(),
                &self.discard,
                cx,
            );
            let done = self.profile.flush();
            cx.spawn_in(w, async move |this, cx| {
                let committed = done.recv().await == Ok(true);
                _ = this.update_in(cx, |d, w, cx| {
                    if committed {
                        return d.finish_quit(w, cx);
                    }
                    let answer = w.prompt(
                        PromptLevel::Warning,
                        "Could not save the session",
                        Some("Saved documents are unaffected. Previously discarded drafts may reappear on restart."),
                        &["Cancel", "Retry", "Close Anyway"],
                        cx,
                    );
                    cx.spawn_in(w, async move |this, cx| {
                        let answer = answer.await;
                        _ = this.update_in(cx, |d, w, cx| match answer {
                            Ok(1) => d.next_dirty(w, cx),
                            Ok(2) => d.finish_quit(w, cx),
                            _ => {
                                d.end(Some("Session not saved. Check profile access and free space.".into()), cx);
                                d.persist(cx);
                            }
                        });
                    }).detach();
                });
            }).detach();
        }
    }
    fn finish_quit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self
            .tabs
            .docs
            .iter()
            .any(|doc| doc.unsaved() && !self.discard.contains(&doc.stamp))
        {
            return self.next_dirty(w, cx);
        }
        for settings in [self.settings_window.take(), self.about_window.take()]
            .into_iter()
            .flatten()
        {
            _ = settings.update(cx, |_, w, _| w.remove_window());
        }
        windows::closed(&self.profile.directory, cx);
        w.remove_window();
    }
    fn confirm(&mut self, stamp: Stamp, after: After, w: &mut Window, cx: &mut Context<Self>) {
        let d = self.tabs.get(stamp.id).unwrap();
        if !d.unsaved() {
            return self.finish(stamp, after, w, cx);
        }
        let answer = w.prompt(
            PromptLevel::Warning,
            "Save changes before closing?",
            Some(&d.title()),
            &["Save", "Don't Save", "Cancel"],
            cx,
        );
        cx.spawn_in(w, async move |this, cx| {
            let answer = answer.await;
            _ = this.update_in(cx, |desk, w, cx| match answer {
                Ok(0) => desk.choose(stamp.id, false, after, w, cx),
                Ok(1) if desk.tabs.valid(stamp) => desk.finish(stamp, after, w, cx),
                _ => desk.end(None, cx),
            });
        })
        .detach()
    }
    fn finish(&mut self, stamp: Stamp, after: After, w: &mut Window, cx: &mut Context<Self>) {
        if after == After::Quit {
            self.discard.push(stamp);
            self.next_dirty(w, cx)
        } else {
            self.tabs.close(stamp.id, || Pane::new("", w, cx));
            self.activate(self.tabs.active, w, cx);
            self.end(None, cx)
        }
    }
}
