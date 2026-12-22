use super::*;
use gpui_component::{
    Colorize as _, ElementExt as _, Icon, IconName,
    menu::{ContextMenuExt, PopupMenuItem},
    tooltip::Tooltip,
};
use std::{collections::HashSet, fs, io, ops::Range, path::Path};

pub(super) struct Entry {
    pub(super) path: PathBuf,
    depth: usize,
    directory: bool,
}
fn entries(root: &Path, expanded: &HashSet<PathBuf>) -> io::Result<Vec<Entry>> {
    let mut list = Vec::new();
    let mut pending = vec![Entry {
        path: root.to_owned(),
        depth: 0,
        directory: true,
    }];
    while let Some(node) = pending.pop() {
        if node.directory && expanded.contains(&node.path) {
            let mut children = vec![];
            for entry in fs::read_dir(&node.path)? {
                let entry = entry?;
                let name = entry.file_name();
                if name.to_string_lossy().starts_with('.') {
                    continue;
                }
                let kind = entry.file_type()?;
                let path = entry.path();
                if kind.is_dir() || kind.is_file() {
                    children.push(Entry {
                        path,
                        depth: node.depth + 1,
                        directory: kind.is_dir(),
                    });
                }
            }
            children.sort_by_cached_key(|e| {
                (
                    !e.directory,
                    e.path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase(),
                )
            });
            pending.extend(children.into_iter().rev());
        }
        list.push(node);
    }
    Ok(list)
}

#[derive(Default)]
pub(super) struct Sidebar {
    pub(super) root: Option<PathBuf>,
    pub(super) pinned: bool,
    pub(super) expanded: HashSet<PathBuf>,
    pub(super) selected: Option<PathBuf>,
    pub(super) recent: Vec<PathBuf>,
    pub(super) files: Vec<Entry>,
    error: Option<String>,
    task: Option<Task<()>>,
    pub(super) overlay: bool,
    pub(super) section_bounds: Option<Bounds<Pixels>>,
}
pub(super) fn narrow(w: &Window) -> bool {
    w.viewport_size().width < px(960.)
}
impl Desk {
    pub(super) fn sidebar_visible(&self, w: &Window) -> bool {
        if self.writing.focus.is_some() {
            return false;
        }
        if narrow(w) {
            self.sidebar.overlay
        } else {
            self.prefs.sidebar
        }
    }
    pub(super) fn toggle_section(&mut self, op: Op, w: &Window, cx: &mut Context<Self>) {
        self.writing.resize = None;
        let show = match op {
            Op::Workspace => {
                self.prefs.show_workspace = !self.prefs.show_workspace;
                self.prefs.show_workspace
            }
            Op::Outline => {
                self.prefs.show_outline = !self.prefs.show_outline;
                self.prefs.show_outline
            }
            Op::Sidebar => {
                if !self.prefs.show_workspace && !self.prefs.show_outline {
                    self.prefs.show_workspace = true;
                    self.prefs.show_outline = true;
                }
                !self.sidebar_visible(w)
            }
            _ => unreachable!(),
        };
        if !self.prefs.show_workspace && !self.prefs.show_outline {
            self.prefs.sidebar = false;
            self.sidebar.overlay = false;
        } else if op == Op::Sidebar || show {
            self.set_sidebar_visible(show, w, cx);
        }
        cx.notify();
    }

    fn set_sidebar_visible(&mut self, show: bool, w: &Window, cx: &mut Context<Self>) {
        if narrow(w) {
            self.sidebar.overlay = show
        } else {
            self.prefs.sidebar = show;
            self.sidebar.overlay = false
        }
        if show && self.prefs.show_workspace {
            self.scan_folder(true, cx)
        }
        cx.notify();
    }
    pub(super) fn open_folder(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(w, async move |this, cx| {
            let Some(folder) = rfd::AsyncFileDialog::new().pick_folder().await else {
                return;
            };
            let path = folder.path().to_path_buf();
            _ = this.update_in(cx, |desk, w, cx| {
                desk.set_project(path, w, cx);
            });
        })
        .detach()
    }
    pub(super) fn scan_folder(&mut self, force: bool, cx: &mut Context<Self>) {
        let side = &mut self.sidebar;
        let parent = self
            .tabs
            .current()
            .disk
            .as_ref()
            .and_then(|d| d.path.parent());
        if !side.pinned
            && let Some(parent) = parent
            && !side
                .root
                .as_ref()
                .is_some_and(|root| parent.starts_with(root))
        {
            let path = parent.to_path_buf();
            *side = Sidebar {
                root: Some(path.clone()),
                expanded: HashSet::from([path]),
                recent: std::mem::take(&mut side.recent),
                overlay: side.overlay,
                ..Default::default()
            };
        } else if !force {
            return;
        }
        let Some(root) = side.root.clone() else {
            return;
        };
        let expanded = side.expanded.clone();
        side.error = None;
        // Replacing the task cancels delivery of an earlier directory listing.
        side.task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { entries(&root, &expanded) })
                .await;
            _ = this.update(cx, |desk, cx| {
                match result {
                    Ok(files) => desk.sidebar.files = files,
                    Err(e) => desk.sidebar.error = Some(format!("Cannot list folder: {e}")),
                }
                cx.notify()
            });
        }));
        cx.notify()
    }
    pub(super) fn select_entry(
        &mut self,
        path: PathBuf,
        directory: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar.selected = Some(path.clone());
        self.persist(cx);
        if directory {
            if !self.sidebar.expanded.remove(&path) {
                self.sidebar.expanded.insert(path);
            }
            self.persist(cx);
            self.scan_folder(true, cx);
            return;
        }
        self.sidebar.overlay = false;
        if !texodus_core::workspace::supported(&path) {
            cx.open_with_system(&path);
            return;
        }
        if let Some((id, _)) = self.tabs.paths().into_iter().find(|(_, p)| *p == path) {
            self.activate(id, w, cx)
        } else {
            self.open(Some(path), w, cx)
        }
    }
    pub(super) fn jump(&mut self, stamp: Stamp, ix: usize, w: &mut Window, cx: &mut Context<Self>) {
        if !self.tabs.valid(stamp) || self.tabs.active != stamp.id {
            return;
        }
        let doc = self.tabs.current();
        let Some(h) = doc
            .view
            .index
            .as_ref()
            .filter(|(s, _)| *s == stamp)
            .and_then(|(_, idx)| idx.headings.get(ix))
        else {
            return;
        };
        let byte = h.byte;
        self.navigate_byte(stamp, byte, w, cx);
    }
    fn file_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let c = PanelColors::new(self.prefs, cx);
        let active = self.tabs.current().disk.as_ref();
        range
            .filter_map(|ix| {
                let entry = self.sidebar.files.get(ix)?;
                let path = entry.path.clone();
                let folder = entry.directory;
                let name = path
                    .file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .to_string();
                let selected = active.is_some_and(|d| d.path == path)
                    || self.sidebar.selected.as_ref() == Some(&path);
                let expanded = self.sidebar.expanded.contains(&path);
                let tip = path.display().to_string();
                let drag = project::Drag { path: path.clone() };
                let target = path.clone();
                let context = path.clone();
                let weak = cx.weak_entity();
                Some(
                    row("file", ix, c)
                        .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                        .drag_over::<project::Drag>(move |style, _, _, _| {
                            if folder { style.bg(c.selected) } else { style }
                        })
                        .on_drop(cx.listener(move |d, drag: &project::Drag, w, cx| {
                            if folder {
                                d.change_files(
                                    project::Change::Move(
                                        drag.path.clone(),
                                        target.join(drag.path.file_name().unwrap_or_default()),
                                    ),
                                    w,
                                    cx,
                                );
                            }
                        }))
                        .pl(px(8. + entry.depth.min(5) as f32 * 14.))
                        .when(selected, |b| b.bg(c.selected).text_color(c.strong))
                        .when(folder, |b| {
                            b.child(
                                Icon::new(if expanded {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .size(px(13.)),
                            )
                        })
                        .child(
                            Icon::new(if folder {
                                IconName::Folder
                            } else {
                                IconName::File
                            })
                            .size(px(14.))
                            .text_color(c.icon),
                        )
                        .child(div().truncate().child(name))
                        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                        .on_click(cx.listener(move |desk, _, w, cx| {
                            desk.select_entry(path.clone(), folder, w, cx)
                        }))
                        .context_menu(move |mut m, _, _| {
                            for (label, kind) in [
                                ("New File…", 0),
                                ("New Folder…", 1),
                                ("Rename…", 2),
                                ("Move to…", 3),
                                ("Show in File Manager", 4),
                                ("Move to Trash…", 5),
                            ] {
                                let path = context.clone();
                                let weak = weak.clone();
                                m = m.item(PopupMenuItem::new(label).on_click(move |_, w, cx| {
                                    _ = weak.update(cx, |d, cx| match kind {
                                        0 => d.project_dialog(
                                            path.clone(),
                                            project::Edit::File,
                                            w,
                                            cx,
                                        ),
                                        1 => d.project_dialog(
                                            path.clone(),
                                            project::Edit::Folder,
                                            w,
                                            cx,
                                        ),
                                        2 => d.project_dialog(
                                            path.clone(),
                                            project::Edit::Rename,
                                            w,
                                            cx,
                                        ),
                                        3 => d.move_to(path.clone(), w, cx),
                                        4 => cx.reveal_path(&path),
                                        _ => d.trash_entry(path.clone(), w, cx),
                                    });
                                }));
                            }
                            m
                        })
                        .into_any_element(),
                )
            })
            .collect()
    }
    fn heading_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let c = PanelColors::new(self.prefs, cx);
        let doc = self.tabs.current();
        let stamp = doc.stamp;
        let Some((s, index)) = &doc.view.index else {
            return Vec::new();
        };
        if *s != stamp {
            return Vec::new();
        }
        range
            .filter_map(|ix| {
                let h = index.headings.get(ix)?;
                let label = h.label.clone();
                Some(
                    row("heading", ix, c)
                        .pl(px(8. + (h.level - 1) as f32 * 8.))
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(c.muted)
                                .child(format!("H{}", h.level)),
                        )
                        .child(div().truncate().child(label.clone()))
                        .tooltip(move |w, cx| Tooltip::new(label.clone()).build(w, cx))
                        .on_click(cx.listener(move |desk, _, w, cx| desk.jump(stamp, ix, w, cx)))
                        .into_any_element(),
                )
            })
            .collect()
    }
    pub(super) fn panel(&self, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = PanelColors::new(self.prefs, cx);
        let side = &self.sidebar;
        let doc = self.tabs.current();
        let count = doc
            .view
            .index
            .as_ref()
            .filter(|(s, _)| *s == doc.stamp)
            .map(|(_, i)| i.headings.len());
        let rows = side.files.len();
        let workspace = section("WORKSPACE", c)
            .child(div().flex_1())
            .child(
                div()
                    .id("rescan")
                    .cursor_pointer()
                    .p_1()
                    .rounded_sm()
                    .hover(move |b| b.bg(c.selected))
                    .tooltip(|w, cx| Tooltip::new("Refresh folder").build(w, cx))
                    .child(Icon::new(IconName::Redo).size(px(13.)))
                    .on_click(cx.listener(|d, _, _, cx| d.scan_folder(true, cx))),
            )
            .child(
                div()
                    .id("open-folder")
                    .cursor_pointer()
                    .p_1()
                    .rounded_sm()
                    .hover(move |b| b.bg(c.selected))
                    .tooltip(|w, cx| Tooltip::new("Open Folder…").build(w, cx))
                    .child(Icon::new(IconName::FolderOpen).size(px(15.)))
                    .on_click(cx.listener(|d, _, w, cx| d.open_folder(w, cx))),
            );
        let share = self.workspace_share();
        let section_box = |weight: u16| {
            v_flex()
                .flex_1()
                .flex_grow(weight as f32)
                .min_h(px(column::SECTION_MIN))
                .overflow_hidden()
        };
        let files = section_box(share)
            .child(workspace)
            .when(side.root.is_none(), |b| {
                b.child(
                    row("pick-folder", 0, c)
                        .child("Open Folder…")
                        .on_click(cx.listener(|d, _, w, cx| d.open_folder(w, cx))),
                )
            })
            .when_some(side.error.clone(), |b, e| {
                b.child(div().px_2().text_xs().child(e))
            })
            .when(rows > 0, |b| {
                b.child(
                    uniform_list("workspace-entries", rows, cx.processor(Self::file_rows))
                        .w_full()
                        .flex_1()
                        .min_h_0(),
                )
            });
        let outline = section_box(1000 - share)
            .child(
                section("OUTLINE", c)
                    .child(div().flex_1())
                    .child(Icon::new(IconName::Menu).size(px(14.))),
            )
            .when(count.unwrap_or_default() == 0, |b| {
                b.child(div().px_2().text_color(c.muted).child(if count.is_some() {
                    "No headings"
                } else {
                    "Updating…"
                }))
            })
            .child(
                uniform_list(
                    ("outline", doc.stamp.id as usize),
                    count.unwrap_or_default(),
                    cx.processor(Self::heading_rows),
                )
                .w_full()
                .flex_1()
                .min_h_0(),
            );
        let sections = v_flex()
            .size_full()
            .on_prepaint({
                let desk = cx.entity();
                move |bounds, _, cx| desk.update(cx, |d, _| d.sidebar.section_bounds = Some(bounds))
            })
            .when(self.prefs.show_workspace, |b| b.child(files))
            .when(self.prefs.show_workspace && self.prefs.show_outline, |b| {
                b.child(self.section_handle(c.divider, cx))
            })
            .when(self.prefs.show_outline, |b| b.child(outline));
        let panel = v_flex()
            .h_full()
            .w(self.sidebar_width(w))
            .flex_shrink_0()
            .bg(c.bg)
            .text_color(c.text)
            .text_size(px(12.5))
            .px(px(9.))
            .py_2()
            .occlude()
            .child(sections);
        if narrow(w) {
            h_flex()
                .absolute()
                .inset_0()
                .bg(rgba(0x00000022))
                .child(panel.shadow_lg())
                .child(
                    div()
                        .id("dismiss-sidebar")
                        .flex_1()
                        .h_full()
                        .occlude()
                        .on_click(cx.listener(|d, _, _, cx| {
                            d.sidebar.overlay = false;
                            cx.notify()
                        })),
                )
                .into_any_element()
        } else {
            panel.into_any_element()
        }
    }
}
fn section(name: &'static str, c: PanelColors) -> Div {
    h_flex()
        .px_2()
        .h(px(34.))
        .flex_shrink_0()
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c.muted)
        .child(name)
}
fn row(name: &'static str, ix: usize, c: PanelColors) -> Stateful<Div> {
    h_flex()
        .id((name, ix))
        .w_full()
        .h(px(29.))
        .px_2()
        .gap_2()
        .rounded_md()
        .cursor_pointer()
        .hover(move |b| b.bg(c.hover))
        .overflow_hidden()
}

#[derive(Clone, Copy)]
struct PanelColors {
    bg: Hsla,
    text: Hsla,
    muted: Hsla,
    icon: Hsla,
    divider: Hsla,
    selected: Hsla,
    strong: Hsla,
    hover: Hsla,
}
impl PanelColors {
    fn new(prefs: Settings, cx: &App) -> Self {
        if prefs.scheme == texodus_core::settings::Scheme::Native {
            return Self {
                bg: rgb(0x222b3d).into(),
                text: rgb(0xced6e6).into(),
                muted: rgb(0x9eacc6).into(),
                icon: rgb(0xa4baff).into(),
                divider: rgb(0x3a465e).into(),
                selected: rgb(0x39496b).into(),
                strong: rgb(0xffffff).into(),
                hover: rgb(0x32405a).into(),
            };
        }
        let t = cx.theme();
        let bg = t.title_bar;
        Self {
            bg,
            text: t.foreground,
            muted: t.foreground.mix_oklab(bg, 0.75),
            icon: t.primary.mix_oklab(t.foreground, 0.60),
            divider: t.border,
            selected: t.primary.mix_oklab(bg, 0.20),
            strong: t.foreground,
            hover: t.foreground.mix_oklab(bg, 0.10),
        }
    }
}

impl Sidebar {
    pub(super) fn snapshot(&self) -> texodus_core::workspace::Workspace {
        texodus_core::workspace::Workspace {
            root: self.root.clone().filter(|_| self.pinned),
            expanded: self.expanded.iter().cloned().collect(),
            selected: self.selected.clone(),
            recent: self.recent.clone(),
        }
    }
    pub(super) fn restore(state: texodus_core::workspace::Workspace) -> Self {
        Self {
            pinned: state.root.is_some(),
            root: state.root,
            expanded: state.expanded.into_iter().collect(),
            selected: state.selected,
            recent: state.recent,
            ..Default::default()
        }
    }
    /// Follow a moved path, or forget a removed one (`to` is `None`). A root that
    /// follows the current document is not part of the saved state, so keep it here.
    pub(super) fn retarget(&mut self, from: &std::path::Path, to: Option<&std::path::Path>) {
        let mut state = self.snapshot();
        state.root = self.root.take();
        if let Some(to) = to {
            state.moved(from, to);
        } else {
            state.recent.retain(|p| !p.starts_with(from));
            state.expanded.retain(|p| !p.starts_with(from));
            state.selected.take_if(|p| p.starts_with(from));
            if !self.pinned {
                state.root.take_if(|p| p.starts_with(from));
            }
        }
        *self = Self {
            pinned: self.pinned,
            overlay: self.overlay,
            ..Self::restore(state)
        };
    }
}
impl Desk {
    pub(super) fn set_project(&mut self, path: PathBuf, w: &Window, cx: &mut Context<Self>) {
        let path = match path.canonicalize() {
            Ok(p) if p.is_dir() => p,
            Ok(_) => {
                self.message = Some("Choose a folder for the workspace".into());
                cx.notify();
                return;
            }
            Err(e) => {
                self.message = Some(e.to_string());
                cx.notify();
                return;
            }
        };
        let recent = std::mem::take(&mut self.sidebar.recent);
        self.sidebar = Sidebar {
            root: Some(path.clone()),
            pinned: true,
            expanded: HashSet::from([path]),
            recent,
            ..Default::default()
        };
        self.prefs.show_workspace = true;
        self.set_sidebar_visible(true, w, cx);
        self.persist(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::Sidebar;
    use std::path::Path;
    fn sidebar(pinned: bool) -> Sidebar {
        Sidebar {
            root: Some("/notes".into()),
            pinned,
            overlay: true,
            expanded: ["/notes".into(), "/notes/sub".into()].into(),
            selected: Some("/notes/a.md".into()),
            recent: vec!["/notes/a.md".into()],
            ..Default::default()
        }
    }
    #[test]
    fn moving_a_file_keeps_the_tree_root() {
        for pinned in [false, true] {
            let mut side = sidebar(pinned);
            side.retarget(Path::new("/notes/a.md"), Some(Path::new("/notes/sub/b.md")));
            assert_eq!(side.root.as_deref(), Some(Path::new("/notes")));
            assert_eq!(side.pinned, pinned);
            assert!(side.overlay && side.expanded.contains(Path::new("/notes/sub")));
            assert_eq!(side.selected.as_deref(), Some(Path::new("/notes/sub/b.md")));
            assert_eq!(side.snapshot().root.is_some(), pinned);
            // Another window can move a folder above this root.
            side.retarget(Path::new("/notes"), Some(Path::new("/archive")));
            assert_eq!(side.root.as_deref(), Some(Path::new("/archive")));
        }
    }
    #[test]
    fn removing_the_automatic_root_lets_the_tree_follow_the_document() {
        let mut side = sidebar(false);
        side.retarget(Path::new("/notes/sub"), None);
        assert_eq!(side.root.as_deref(), Some(Path::new("/notes")));
        assert!(!side.expanded.contains(Path::new("/notes/sub")));
        side.retarget(Path::new("/notes"), None);
        assert!(side.root.is_none() && side.selected.is_none() && side.recent.is_empty());
    }
}
