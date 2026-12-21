use super::*;
use gpui_component::{
    Colorize as _, Icon, IconName,
    input::{self, Input, InputEvent},
    kbd::Kbd,
};

struct Entry {
    label: SharedString,
    group: SharedString,
    action: Box<dyn Action>,
    checked: bool,
    shortcut: Option<Kbd>,
    swatch: Option<[Hsla; 3]>,
    file: Option<PathBuf>,
}

pub(super) struct Palette {
    pub(super) input: Entity<InputState>,
    pub(super) quick: bool,
    note: String,
    task: Option<Task<()>>,
    entries: Vec<Entry>,
    native: bool,
    matches: Vec<usize>,
    selected: usize,
    scroll: ScrollHandle,
    _changes: Subscription,
}

fn score(label: &str, group: &str, query: &str) -> Option<u8> {
    let label = label.to_lowercase();
    if query.is_empty() || label == query {
        return Some(0);
    }
    if label.starts_with(query) {
        return Some(1);
    }
    if label.contains(query) {
        return Some(2);
    }
    let text = format!("{} {label}", group.to_lowercase());
    query
        .split_whitespace()
        .all(|word| text.contains(word))
        .then_some(3)
}

impl Desk {
    fn palette_entries(&self, w: &Window, cx: &App) -> Vec<Entry> {
        use Op::*;
        let mut entries = Vec::new();
        let focus = self.document_focus(cx);
        let doc = self.tabs.current();
        for group in menu::menus(self.prefs) {
            for item in group.items {
                let MenuItem::Action {
                    name,
                    action,
                    checked,
                    disabled: false,
                    ..
                } = item
                else {
                    continue;
                };
                let op = action.as_any().downcast_ref::<Command>().map(|c| c.0);
                let checked = match op {
                    Some(Palette) => continue,
                    Some(Reopen) if self.tabs.recently_closed().is_none() => continue,
                    Some(Next | Previous) if self.tabs.docs.len() < 2 => continue,
                    Some(op @ (MoveLeft | MoveRight)) if self.move_target(op).is_none() => continue,
                    Some(Bold | Italic | Code | Format(_)) | None
                        if self.effective_layout() == Layout::Preview =>
                    {
                        continue;
                    }
                    Some(Focus) => self.writing.focus.is_some(),
                    Some(Pin) => doc.pinned,
                    Some(Sidebar) => self.sidebar_visible(w),
                    Some(Sync) => self.prefs.sync,
                    Some(Editor) => self.prefs.layout == Layout::Editor,
                    Some(Split) => self.prefs.layout == Layout::Split,
                    Some(Preview) => self.effective_layout() == Layout::Preview,
                    Some(System) => self.prefs.theme == Appearance::System,
                    Some(Dark) => self.prefs.theme == Appearance::Dark,
                    Some(Light) => self.prefs.theme == Appearance::Light,
                    _ => checked,
                };
                entries.push(Entry {
                    label: name,
                    group: group.name.clone(),
                    checked,
                    swatch: None,
                    file: None,
                    shortcut: Kbd::binding_for_action_in(action.as_ref(), &focus, w),
                    action,
                });
            }
        }
        // Keep the most common document actions first when opening without a query.
        entries.sort_by_key(|e| match e.group.as_ref() {
            "File" => 0,
            "Edit" => 1,
            "View" => 2,
            _ => 3,
        });
        for (group, families) in [
            ("Theme", std::slice::from_ref(&themes::NATIVE)),
            ("Texodus Theme", themes::TEXODUS),
            ("GPUI Theme", themes::COMPONENT),
        ] {
            for family in families {
                entries.push(Entry {
                    label: family.label.into(),
                    group: group.into(),
                    action: Box::new(Command(Scheme(family.scheme))),
                    checked: self.prefs.scheme == family.scheme,
                    shortcut: None,
                    swatch: Some(family.swatch(cx)),
                    file: None,
                });
            }
        }
        entries
    }

    pub(super) fn open_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(w, cx).placeholder("Search commands and themes…"));
        let changes = cx.subscribe(&input, |d, field, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(p) = &mut d.palette
            {
                p.filter(&field.read(cx).value());
                cx.notify();
            }
        });
        let entries = self.palette_entries(w, cx);
        self.palette = Some(Palette {
            quick: false,
            note: String::new(),
            task: None,
            native: self.prefs.scheme == texodus_core::settings::Scheme::Native,
            matches: (0..entries.len()).collect(),
            entries,
            selected: 0,
            scroll: ScrollHandle::new(),
            input: input.clone(),
            _changes: changes,
        });
        input.focus_handle(cx).focus(w, cx);
        cx.notify();
    }

    pub(super) fn close_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        self.document_focus(cx).focus(w, cx);
        cx.notify();
    }

    fn run_choice(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.palette else { return };
        let Some(entry) = p.entries.get(index) else {
            return;
        };
        let file = entry.file.clone();
        let action = entry.action.boxed_clone();
        self.close_palette(w, cx);
        // Dispatch after returning focus so native Edit actions target the document.
        if let Some(path) = file {
            self.open(Some(path), w, cx)
        } else {
            w.dispatch_action(action, cx);
        }
    }

    fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.palette
            && !p.matches.is_empty()
        {
            p.selected =
                (p.selected as isize + delta).rem_euclid(p.matches.len() as isize) as usize;
            p.scroll.scroll_to_item(p.selected);
            cx.notify();
        }
    }
}

impl Palette {
    fn filter(&mut self, query: &str) {
        let q = query.trim().to_lowercase();
        let mut results: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                (if self.quick {
                    texodus_core::workspace::rank(&format!("{}/{}", e.group, e.label), &q)
                } else {
                    score(&e.label, &e.group, &q)
                })
                .map(|rank| (rank, i))
            })
            .collect();
        results.sort_unstable();
        self.matches = results.into_iter().take(200).map(|(_, i)| i).collect();
        self.selected = 0;
        self.scroll.scroll_to_top_of_item(0);
    }

    pub(super) fn render(&self, w: &Window, cx: &Context<Desk>) -> impl IntoElement + use<> {
        let t = cx.theme();
        let accent = if self.native {
            Hsla::from(rgb(if t.is_dark() { 0x60adff } else { 0x0869cf }))
        } else {
            t.primary
        };
        let active = accent.mix_oklab(t.background, 0.16);
        let hover = t.foreground.mix_oklab(t.background, 0.07);
        let muted = t.foreground.mix_oklab(t.background, 0.69);
        let height = (w.viewport_size().height - px(206.)).min(px(328.));
        let mut rows = v_flex()
            .id("command-results")
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .max_h(height)
            .p_1();
        for (pos, &ix) in self.matches.iter().enumerate() {
            let e = &self.entries[ix];
            let selected = pos == self.selected;
            rows = rows.child(
                h_flex()
                    .id(("command", ix))
                    .h(px(36.))
                    .w_full()
                    .flex_shrink_0()
                    .rounded_md()
                    .gap_2()
                    .px_3()
                    .cursor_pointer()
                    .when(selected, |b| b.bg(active))
                    .when(!selected, |b| b.hover(move |b| b.bg(hover)))
                    .child(div().w(px(16.)).when(e.checked, |b| {
                        b.child(Icon::new(IconName::Check).size(px(14.)))
                    }))
                    .child(div().flex_1().min_w_0().truncate().child(e.label.clone()))
                    .child(
                        div()
                            .max_w(px(210.))
                            .truncate()
                            .text_xs()
                            .text_color(muted)
                            .child(e.group.clone()),
                    )
                    .child(
                        h_flex()
                            .w(px(68.))
                            .justify_end()
                            .when_some(e.swatch, |b, colors| {
                                b.child(
                                    h_flex()
                                        .w(px(42.))
                                        .h(px(15.))
                                        .rounded(px(4.))
                                        .overflow_hidden()
                                        .border_1()
                                        .border_color(t.border)
                                        .children(
                                            colors.map(|color| div().h_full().flex_1().bg(color)),
                                        ),
                                )
                            })
                            .when_some(e.shortcut.clone(), |b, k| b.child(k.appearance(false))),
                    )
                    .on_click(cx.listener(move |d, _, w, cx| d.run_choice(ix, w, cx))),
            );
        }
        if self.matches.is_empty() {
            rows = rows.child(
                div()
                    .py_5()
                    .text_center()
                    .text_color(muted)
                    .child("No matching commands"),
            );
        }
        let panel = v_flex()
            .w(px(540.))
            .rounded_xl()
            .bg(t.background)
            .text_color(t.foreground)
            .shadow_lg()
            .border_1()
            .border_color(t.border)
            .overflow_hidden()
            .capture_action(cx.listener(|d, _: &input::MoveUp, _, cx| {
                cx.stop_propagation();
                d.step(-1, cx)
            }))
            .capture_action(cx.listener(|d, _: &input::MoveDown, _, cx| {
                cx.stop_propagation();
                d.step(1, cx)
            }))
            .capture_action(cx.listener(|d, _: &input::Escape, w, cx| {
                cx.stop_propagation();
                d.close_palette(w, cx)
            }))
            .capture_action(cx.listener(|d, _: &input::Enter, w, cx| {
                if d.palette.as_ref().is_some_and(|p| {
                    p.input
                        .update(cx, |state, cx| state.marked_text_range(w, cx).is_some())
                }) {
                    return;
                }
                cx.stop_propagation();
                if let Some(p) = &d.palette
                    && let Some(&ix) = p.matches.get(p.selected)
                {
                    d.run_choice(ix, w, cx)
                }
            }))
            .on_mouse_down_out(cx.listener(|d, _, w, cx| {
                cx.stop_propagation();
                d.close_palette(w, cx)
            }))
            .child(
                h_flex()
                    .px_3()
                    .h(px(49.))
                    .gap_2()
                    .border_b_1()
                    .border_color(t.border)
                    .child(Icon::new(IconName::Search).size(px(18.)).text_color(muted))
                    .child(Input::new(&self.input).appearance(false).cleanable(true)),
            )
            .child(rows)
            .child(
                h_flex()
                    .px_4()
                    .h(px(33.))
                    .gap_4()
                    .bg(t.muted)
                    .rounded_b_xl()
                    .text_xs()
                    .text_color(muted)
                    .child("↑ ↓  Navigate")
                    .child("↵  Run")
                    .child(div().flex_1())
                    .child(if self.note.is_empty() {
                        "Esc  Close".to_string()
                    } else {
                        self.note.clone()
                    }),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000038))
            .flex()
            .justify_center()
            .items_start()
            .pt(px(80.))
            .child(panel)
    }
}

impl Entry {
    fn file(path: PathBuf, root: Option<&std::path::Path>, recent: bool) -> Self {
        let label = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .to_string()
            .into();
        let parent = path.parent().unwrap_or(&path);
        let relative = parent
            .strip_prefix(root.unwrap_or(std::path::Path::new("")))
            .unwrap_or(parent)
            .display()
            .to_string();
        let group = if recent {
            format!("Recent · {relative}")
        } else {
            relative
        };

        Self {
            label,
            group: group.into(),
            file: Some(path),
            action: Box::new(Command(Op::Open)),
            checked: false,
            shortcut: None,
            swatch: None,
        }
    }
}
impl Desk {
    pub(super) fn open_quick(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_palette(w, cx);
        let root = self.sidebar.root.clone().or_else(|| {
            self.tabs
                .current()
                .disk
                .as_ref()
                .and_then(|d| d.path.parent().map(PathBuf::from))
        });
        let entries = self
            .sidebar
            .recent
            .iter()
            .cloned()
            .map(|p| Entry::file(p, root.as_deref(), true))
            .collect::<Vec<_>>();
        let p = self.palette.as_mut().unwrap();
        p.quick = true;
        p.entries = entries;
        p.filter("");
        p.note = if root.is_some() {
            "Indexing…"
        } else {
            "Open a folder to search a project"
        }
        .into();
        p.input.update(cx, |s, cx| {
            s.set_placeholder("Open file by name or path…", w, cx)
        });
        if let Some(root) = root {
            p.task = Some(cx.spawn_in(w, async move |this, cx| {
                let base = root.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move { texodus_core::workspace::index(&base) })
                    .await;
                _ = this.update_in(cx, |d, _, cx| {
                    if let Some(p) = &mut d.palette
                        && p.quick
                    {
                        match result {
                            Ok(index) => {
                                p.note = if index.limited {
                                    "Partial index · refine query".into()
                                } else if index.skipped > 0 {
                                    format!("{} folders unavailable", index.skipped)
                                } else {
                                    "Esc  Close".into()
                                };
                                let existing = std::collections::HashSet::<_>::from_iter(
                                    p.entries.iter().filter_map(|e| e.file.clone()),
                                );
                                p.entries.extend(
                                    index
                                        .paths
                                        .into_iter()
                                        .filter(|path| !existing.contains(path))
                                        .map(|path| Entry::file(path, Some(&root), false)),
                                );
                            }
                            Err(e) => p.note = format!("Cannot index workspace · {e}"),
                        }
                        p.filter(&p.input.read(cx).value());
                        cx.notify();
                    }
                });
            }));
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::score;
    #[test]
    fn search_prioritizes_titles_and_matches_across_words() {
        assert!(score("Save", "File", "save") < score("Save As…", "File", "save"));
        assert!(score("Save As…", "File", "save") < score("Auto Save", "File", "save"));
        assert!(score("Dark Theme", "View", "theme dark").is_some());
        assert!(score("Nord", "Texodus Theme", "nord tex").is_some());
        assert!(score("Nord", "Texodus Theme", "nord gpui").is_none());
    }
}
