use super::*;
use profile::Signal;
use std::time::Duration;
use texodus_core::{
    session::Session,
    sync::{Observation, Probe},
};

impl Desk {
    pub(super) fn persist(&self, cx: &mut App) {
        if !self.restoring {
            self.profile
                .persist(self.prefs, &self.tabs, self.sidebar.snapshot(), &[], cx);
            windows::paths(self, cx);
        }
    }
    // Throttle rather than debounce so continuous typing also reaches disk.
    pub(super) fn checkpoint_soon(&mut self, cx: &mut Context<Self>) {
        if self.checkpoint.is_some() || self.restoring {
            return;
        }
        self.checkpoint = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(750))
                .await;
            _ = this.update(cx, |d, cx| {
                d.checkpoint = None;
                d.persist(cx);
            });
        }));
    }
    pub(super) fn restore(
        &mut self,
        initial: Option<PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.restoring = true;
        self.busy = true;
        let origin = self.tabs.current().stamp;
        let path = self.profile.directory.join("session.json");
        let enabled = self.prefs.restore_session;
        let folder = initial.as_ref().filter(|p| p.is_dir()).cloned();
        cx.spawn_in(w, async move |this, cx| {
            let (files, error, workspace) = cx
                .background_executor()
                .spawn(async move {
                    let (mut session, error) = match Session::load(&path) {
                        Ok(session) => (session, None),
                        Err(error) => (
                            Session::default(),
                            Some(format!("Session unavailable: {error}")),
                        ),
                    };
                    {
                        if !enabled {
                            session.only_drafts();
                        }
                        if let Some(folder) = &folder {
                            let root = folder.canonicalize().unwrap_or(folder.clone());
                            session.workspace.root = Some(root.clone());
                            session.workspace.expanded = vec![root];
                            session.workspace.selected = None;
                        }
                        let workspace = session.workspace.clone();
                        (
                            session.recover(
                                if folder.is_some() { None } else { initial },
                                path.parent(),
                            ),
                            error,
                            workspace,
                        )
                    }
                })
                .await;
            _ = this.update_in(cx, |desk, w, cx| {
                desk.sidebar = sidebar::Sidebar::restore(workspace);
                let count = files.recovered;
                let errors = files.install_with(&mut desk.tabs, origin, |s, pos| {
                    let mut pane = Pane::new(s, w, cx);
                    pane.pending_editor = Some(pos.clone());
                    pane.pending_preview = Some(ListOffset {
                        item_ix: pos.block,
                        offset_in_item: px(pos.offset.max(0) as f32),
                    });
                    pane
                });
                if count > 0 {
                    let noun = if count == 1 { "tab" } else { "tabs" };
                    desk.message = Some(format!(
                        "Recovered {count} unsaved {noun} · Review and save your changes."
                    ));
                }
                for id in windows::duplicates(desk, cx) {
                    if desk.tabs.get(id).is_some_and(|d| !d.dirty()) {
                        desk.tabs.close(id, || Pane::new("", w, cx));
                    }
                }
                desk.restoring = false;
                desk.busy = false;
                if let Some(msg) = error.or_else(|| {
                    errors
                        .first()
                        .map(|e| format!("{} restore issue(s): {e}", errors.len()))
                }) {
                    desk.message = Some(msg);
                }
                desk.activate(desk.tabs.active, w, cx);
                // The restored folder is otherwise listed only after its first change.
                if desk.sidebar_visible(w) && desk.prefs.show_workspace {
                    desk.scan_folder(true, cx);
                }
            });
        })
        .detach()
    }

    pub(super) fn measure_window(&mut self, w: &Window) {
        let b = w.window_bounds().get_bounds();
        self.profile.bounds = Some(
            [b.origin.x, b.origin.y, b.size.width, b.size.height]
                .map(|p| f32::from(p).round() as i32),
        );
    }
    pub(super) fn listen(
        events: async_channel::Receiver<Signal>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.observe_window_bounds(w, |d, w, cx| {
            d.measure_window(w);
            d.checkpoint_soon(cx);
        })
        .detach();
        cx.observe_window_activation(w, |desk, w, cx| {
            if w.is_window_active() {
                desk.menu_state = None;
                cx.notify();
                windows::active(w.window_handle(), cx);
                desk.scan_folder(true, cx);
                desk.refresh_resources(cx);
                desk.profile.check()
            } else if desk.writing.resize.take().is_some() {
                cx.notify();
            }
        })
        .detach();
        cx.spawn_in(w, async move |this, cx| {
            while let Ok(first) = events.recv().await {
                cx.background_executor()
                    .timer(Duration::from_millis(180))
                    .await;
                let batch =
                    std::iter::once(first).chain(std::iter::from_fn(|| events.try_recv().ok()));
                let Ok(probes) = this.update_in(cx, |desk, _, cx| {
                    let mut tree = false;
                    for signal in batch {
                        tree |= matches!(signal, Signal::Tree);
                        if let Signal::Error(error) = signal {
                            desk.message = Some(error);
                            cx.notify()
                        }
                    }
                    if tree {
                        desk.scan_folder(true, cx);
                        desk.refresh_resources(cx);
                    }
                    if desk.busy {
                        desk.profile.check();
                        return vec![];
                    }
                    desk.tabs
                        .docs
                        .iter()
                        .filter_map(|d| d.probe())
                        .collect::<Vec<_>>()
                }) else {
                    break;
                };
                for probe in probes {
                    let (probe, event) = cx
                        .background_executor()
                        .spawn(async move {
                            let result = probe.read();
                            (probe, result)
                        })
                        .await;
                    _ = this.update_in(cx, |desk, w, cx| desk.observed(probe, event, false, w, cx));
                }
            }
        })
        .detach()
    }
    fn observed(
        &mut self,
        probe: Probe,
        event: Observation,
        explicit: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active = self.tabs.active == probe.stamp.id;
        let Some(doc) = self.tabs.get_mut(probe.stamp.id) else {
            return;
        };
        if self.busy || !doc.accepts(&probe) {
            self.profile.check();
            return;
        }
        let input = doc.view.input.clone();
        if input.update(cx, |s, cx| s.marked_text_range(w, cx).is_some()) {
            self.profile.check();
            return;
        }
        let prior = doc.external;
        if let Some(text) = doc.reconcile(&probe, event, explicit) {
            if active {
                gpui_component::WindowExt::clear_text_selection(w, cx);
            }
            doc.view.timer = None;
            let offset = input.read(cx).scroll_offset();
            let pos = input.read(cx).cursor_position();
            let focused = input.focus_handle(cx).is_focused(w);
            input.update(cx, |state, cx| {
                state.set_value(text, w, cx);
                if focused {
                    use gpui_component::input::{Position, RopeExt};
                    let line = (pos.line as usize).min(state.text().lines_len().saturating_sub(1));
                    let col =
                        (pos.character as usize).min(state.text().slice_line(line).chars().count());
                    state.set_cursor_position(Position::new(line as u32, col as u32), w, cx);
                }
                state.set_scroll_offset(offset, cx);
            });
            self.persist(cx);
            if active {
                self.refresh(cx)
            }
            cx.notify();
        } else if prior != doc.external {
            self.schedule(probe.stamp.id, w, cx);
            self.persist(cx);
            cx.notify()
        }
    }
    pub(super) fn reload(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || windows::mutating(cx) {
            return;
        }
        let doc = self.tabs.current();
        let Some(probe) = doc.probe() else { return };
        let confirm = doc.dirty().then(|| {
            w.prompt(
                PromptLevel::Warning,
                "Discard your edits and reload from disk?",
                Some(&doc.title()),
                &["Reload", "Cancel"],
                cx,
            )
        });
        self.busy = true;
        windows::busy(self, cx);
        cx.spawn_in(w, async move |this, cx| {
            let result = if let Some(answer) = confirm
                && !matches!(answer.await, Ok(0))
            {
                None
            } else {
                Some(
                    cx.background_executor()
                        .spawn(async move {
                            let event = probe.reload();
                            (probe, event)
                        })
                        .await,
                )
            };
            _ = this.update_in(cx, |desk, w, cx| {
                desk.busy = false;
                windows::busy(desk, cx);
                if let Some((probe, event)) = result {
                    desk.observed(probe, event, true, w, cx)
                }
                cx.notify()
            });
        })
        .detach()
    }
    pub(super) fn schedule(&mut self, id: Id, w: &mut Window, cx: &mut Context<Self>) {
        self.checkpoint_soon(cx);
        let Some(d) = self.tabs.get_mut(id) else {
            return;
        };
        d.view.timer = None;
        if !self.prefs.auto_save || !d.can_auto_save() {
            return;
        }
        let stamp = d.stamp;
        d.view.timer = Some(cx.spawn_in(w, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            loop {
                let retry = this.update_in(cx, |desk, w, cx| {
                    if !desk.prefs.auto_save || !desk.tabs.valid(stamp) {
                        return false;
                    }
                    let doc = desk.tabs.get(id).unwrap();
                    if !doc.can_auto_save() {
                        return false;
                    }
                    if desk.busy
                        || windows::mutating(cx)
                        || doc
                            .view
                            .input
                            .update(cx, |state, cx| state.marked_text_range(w, cx).is_some())
                    {
                        return true;
                    }
                    desk.auto_save(id, w, cx);
                    false
                });
                if !matches!(retry, Ok(true)) {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
            }
        }));
    }
}
