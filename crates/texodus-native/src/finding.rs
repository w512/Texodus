//! Results of a project search, docked below the document.
use super::*;
use gpui_component::{
    Icon, IconName,
    input::{self, Input, InputEvent},
};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use texodus_core::{
    project_search::{self, FileHits, Hit, Summary},
    search::Options,
};

enum Row {
    File(PathBuf, usize),
    Match(PathBuf, Hit),
}
pub(super) struct Finder {
    pub(super) input: Entity<InputState>,
    pub(super) options: Options,
    rows: Vec<Row>,
    files: usize,
    pub(super) selected: Option<usize>,
    root: Option<PathBuf>,
    pub(super) searching: bool,
    summary: Summary,
    error: Option<String>,
    scroll: UniformListScrollHandle,
    stop: Arc<AtomicBool>,
    task: Option<Task<()>>,
    _changes: Subscription,
}
impl Drop for Finder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
impl Finder {
    pub(super) fn matches(&self) -> usize {
        self.rows.len() - self.files
    }
    fn add(&mut self, file: FileHits) {
        self.files += 1;
        self.rows
            .push(Row::File(file.path.clone(), file.hits.len()));
        self.rows.extend(
            file.hits
                .into_iter()
                .map(|hit| Row::Match(file.path.clone(), hit)),
        );
    }
    /// Move to the neighbouring match, skipping file names.
    fn step(&mut self, back: bool) {
        let count = self.rows.len();
        let mut ix = self
            .selected
            .unwrap_or(if back { 0 } else { count.max(1) - 1 });
        for _ in 0..count {
            ix = if back { ix + count - 1 } else { ix + 1 } % count;
            if matches!(self.rows[ix], Row::Match(..)) {
                self.selected = Some(ix);
                self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
                return;
            }
        }
    }
    fn status(&self) -> String {
        if self.root.is_none() {
            return "Open a folder to search a project".into();
        }
        let plural = |n: usize, one, many| format!("{n} {}", if n == 1 { one } else { many });
        let mut text = if self.files > 0 {
            format!(
                "{}{} in {}",
                plural(self.matches(), "match", "matches"),
                if self.summary.limited { "+" } else { "" },
                plural(self.files, "file", "files")
            )
        } else if self.searching {
            String::new()
        } else {
            "No matches".into()
        };
        if self.searching {
            text.push('…');
        }
        if self.summary.skipped > 0 {
            text.push_str(&format!(" · {} skipped", self.summary.skipped));
        }
        text
    }
}

impl Desk {
    /// The open folder, or the folder of the current document.
    pub(super) fn project_root(&self) -> Option<PathBuf> {
        self.sidebar.root.clone().or_else(|| {
            let disk = self.tabs.current().disk.as_ref()?;
            disk.path.parent().map(PathBuf::from)
        })
    }
    pub(super) fn find_in_project(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.leave_focus(w, cx);
        let selected = self.tabs.current().view.input.read(cx).selected_value();
        let selected =
            (!selected.trim().is_empty() && selected.len() <= 1024 && !selected.contains('\n'))
                .then(|| selected.to_string());
        let input = if let Some(f) = &self.finder {
            f.input.clone()
        } else {
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder("Find in project…")
                    .validate(|s, _| s.chars().count() <= 1024)
            });
            let changes = cx.subscribe_in(&input, w, |d, _, event: &InputEvent, w, cx| {
                if matches!(event, InputEvent::Change) {
                    d.search_project(w, cx);
                }
            });
            self.finder = Some(Finder {
                input: input.clone(),
                options: Options::default(),
                rows: vec![],
                files: 0,
                selected: None,
                root: self.project_root(),
                searching: false,
                summary: Summary::default(),
                error: None,
                scroll: UniformListScrollHandle::new(),
                stop: Arc::default(),
                task: None,
                _changes: changes,
            });
            input
        };
        if let Some(text) = selected
            && input.read(cx).value().as_str() != text
        {
            input.update(cx, |s, cx| s.set_value(text, w, cx));
            self.search_project(w, cx);
        }
        input.focus_handle(cx).focus(w, cx);
        w.dispatch_action(Box::new(input::SelectAll), cx);
        cx.notify();
    }
    pub(super) fn close_finder(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.finder = None;
        self.document_focus(cx).focus(w, cx);
        cx.notify();
    }
    pub(super) fn search_project(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let root = self.project_root();
        // Search what the user sees, including edits that are not saved yet.
        let mut open: std::collections::HashMap<_, _> = windows::open_texts(cx.entity_id(), cx)
            .into_iter()
            .collect();
        for doc in &self.tabs.docs {
            if let Some(disk) = &doc.disk {
                open.insert(disk.path.clone(), doc.view.input.read(cx).text().clone());
            }
        }
        let Some(f) = &mut self.finder else { return };
        f.stop.store(true, Ordering::Relaxed);
        f.stop = Arc::default();
        f.rows.clear();
        f.files = 0;
        f.selected = None;
        f.error = None;
        f.summary = Summary::default();
        f.root = root.clone();
        f.scroll.scroll_to_item(0, ScrollStrategy::Top);
        let query = f.input.read(cx).value().to_string();
        f.searching = !query.is_empty() && root.is_some();
        cx.notify();
        let Some(root) = root.filter(|_| f.searching) else {
            f.task = None;
            return;
        };
        let (options, stop) = (f.options, f.stop.clone());
        // Replacing the task cancels delivery of earlier results.
        f.task = Some(cx.spawn_in(w, async move |this, cx| {
            let timer = cx.background_executor().clone();
            timer.timer(Duration::from_millis(200)).await;
            let (tx, rx) = async_channel::unbounded();
            let work = cx.background_executor().spawn(async move {
                project_search::search(
                    &root,
                    &query,
                    options,
                    |path| open.get(path).map(|text| text.to_string()),
                    |file| {
                        if let Some(file) = file {
                            _ = tx.try_send(file);
                        }
                        !stop.load(Ordering::Relaxed)
                    },
                )
            });
            while let Ok(first) = rx.recv().await {
                let updated = this.update(cx, |d, cx| {
                    if let Some(f) = &mut d.finder {
                        f.add(first);
                        while let Ok(file) = rx.try_recv() {
                            f.add(file);
                        }
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    return;
                }
                timer.timer(Duration::from_millis(50)).await;
            }
            let result = work.await;
            _ = this.update(cx, |d, cx| {
                if let Some(f) = &mut d.finder {
                    f.searching = false;
                    match result {
                        Ok(summary) => f.summary = summary,
                        Err(error) => f.error = Some(error),
                    }
                    cx.notify();
                }
            });
        }));
    }
    pub(super) fn open_match(&mut self, ix: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = &mut self.finder else { return };
        let Some(Row::Match(path, hit)) = f.rows.get(ix) else {
            return;
        };
        let (path, hit) = (path.clone(), hit.clone());
        f.selected = Some(ix);
        cx.notify();
        if let Some((id, _)) = self.tabs.paths().into_iter().find(|(_, p)| *p == path) {
            self.activate(id, w, cx);
            self.show_match(hit, w, cx);
        } else {
            self.open_at(path, hit, w, cx);
        }
    }
    /// Select the match in the current document. In Preview Only, scroll to its block.
    pub(super) fn show_match(&mut self, hit: Hit, w: &mut Window, cx: &mut Context<Self>) {
        let id = self.tabs.active;
        cx.spawn_in(w, async move |this, cx| {
            // A newly opened document needs a moment before it can scroll.
            for _ in 0..60 {
                let Ok(waiting) = this.update(cx, |d, cx| {
                    let doc = d.tabs.current();
                    doc.stamp.id == id
                        && if d.effective_layout() == Layout::Preview {
                            doc.view.rendered != Some(doc.stamp)
                        } else {
                            doc.view.input.read(cx).line_height().is_none()
                        }
                }) else {
                    return;
                };
                if !waiting {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
            }
            _ = this.update_in(cx, |d, w, cx| {
                if d.tabs.active != id {
                    return;
                }
                let input = d.tabs.current().view.input.clone();
                let Some(range) = hit.locate(&input.read(cx).value()) else {
                    d.message = Some("This match is no longer in the document".into());
                    cx.notify();
                    return;
                };
                if d.effective_layout() == Layout::Preview {
                    d.navigate_byte(d.tabs.current().stamp, range.start, w, cx);
                } else {
                    d.select_match(range, w, cx);
                    d.sync(id, w, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn match_rows(
        &mut self,
        range: std::ops::Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(f) = &self.finder else {
            return vec![];
        };
        let t = cx.theme();
        let accent = palette::accent(
            self.prefs.scheme == texodus_core::settings::Scheme::Native,
            cx,
        );
        let root = f.root.as_deref().unwrap_or(Path::new(""));
        range
            .filter_map(|ix| {
                let base = h_flex()
                    .id(("project-match", ix))
                    .w_full()
                    .h(px(26.))
                    .px_3()
                    .gap_2()
                    .overflow_hidden();
                Some(match f.rows.get(ix)? {
                    Row::File(path, count) => base
                        .child(
                            Icon::new(IconName::File)
                                .size(px(14.))
                                .text_color(t.muted_foreground),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(
                                    path.strip_prefix(root)
                                        .unwrap_or(path)
                                        .display()
                                        .to_string(),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.muted_foreground)
                                .child(count.to_string()),
                        )
                        .into_any_element(),
                    Row::Match(_, hit) => {
                        let hover = t.muted;
                        let mark = HighlightStyle {
                            background_color: Some(accent.opacity(0.28)),
                            font_weight: Some(FontWeight::SEMIBOLD),
                            ..Default::default()
                        };
                        base.cursor_pointer()
                            .when(f.selected == Some(ix), |b| b.bg(accent.opacity(0.18)))
                            .when(f.selected != Some(ix), |b| b.hover(move |b| b.bg(hover)))
                            .child(
                                div()
                                    .w(px(52.))
                                    .flex_shrink_0()
                                    .text_right()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .child(hit.line.to_string()),
                            )
                            .child(
                                div().flex_1().min_w_0().truncate().child(
                                    StyledText::new(hit.excerpt.clone())
                                        .with_highlights([(hit.mark.clone(), mark)]),
                                ),
                            )
                            .on_click(cx.listener(move |d, _, w, cx| d.open_match(ix, w, cx)))
                            .into_any_element()
                    }
                })
            })
            .collect()
    }
    pub(super) fn finder_panel(&self, w: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self
            .finder
            .as_ref()
            .filter(|_| self.writing.focus.is_none())?;
        let height = (w.viewport_size().height * 0.38).min(px(300.));
        let (rows, scroll, error) = (f.rows.len(), f.scroll.clone(), f.error.clone());
        let status = f.status();
        let input = f.input.clone();
        let options = f.options;
        macro_rules! flag {
            ($label:expr, $field:ident) => {
                self.search_flag(
                    $label,
                    options.$field,
                    |d, w, cx| {
                        if let Some(f) = &mut d.finder {
                            f.options.$field = !f.options.$field;
                        }
                        d.search_project(w, cx)
                    },
                    cx,
                )
            };
        }
        let header = h_flex()
            .flex_shrink_0()
            .h(px(40.))
            .px_3()
            .gap_1()
            .child(Icon::new(IconName::Search).size(px(15.)))
            .child(Input::new(&input).appearance(false).flex_1().min_w_0())
            .child(flag!("Aa", case_sensitive))
            .child(flag!("Word", whole_word))
            .child(flag!(".*", regex))
            .child(
                div()
                    .px_2()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(status),
            )
            .child(self.writing_button("Search again", "↻", |d, w, cx| d.search_project(w, cx), cx))
            .child(self.writing_button(
                "Close project search",
                "×",
                |d, w, cx| d.close_finder(w, cx),
                cx,
            ));
        let list = uniform_list("project-matches", rows, cx.processor(Self::match_rows))
            .track_scroll(&scroll)
            .w_full()
            .flex_1()
            .min_h_0();
        let t = cx.theme();
        Some(
            v_flex()
                .id("project-search")
                .w_full()
                .h(height)
                .flex_shrink_0()
                .border_t_1()
                .border_color(t.border)
                .bg(t.background)
                .text_color(t.foreground)
                .capture_action(cx.listener(|d, _: &input::MoveUp, _, cx| {
                    cx.stop_propagation();
                    if let Some(f) = &mut d.finder {
                        f.step(true);
                    }
                    cx.notify();
                }))
                .capture_action(cx.listener(|d, _: &input::MoveDown, _, cx| {
                    cx.stop_propagation();
                    if let Some(f) = &mut d.finder {
                        f.step(false);
                    }
                    cx.notify();
                }))
                .capture_action(cx.listener(|d, _: &input::Enter, w, cx| {
                    let Some(f) = &mut d.finder else { return };
                    if f.input
                        .update(cx, |s, cx| s.marked_text_range(w, cx).is_some())
                    {
                        return;
                    }
                    cx.stop_propagation();
                    if f.selected.is_none() {
                        f.step(false);
                    }
                    if let Some(ix) = f.selected {
                        d.open_match(ix, w, cx);
                    }
                }))
                .child(header)
                .when_some(error, |b, error| {
                    b.child(
                        div()
                            .px_3()
                            .text_xs()
                            .text_color(rgb(0xd38a29))
                            .child(error.chars().take(240).collect::<String>()),
                    )
                })
                .child(list)
                .into_any_element(),
        )
    }
}
