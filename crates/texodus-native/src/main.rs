mod about;
mod chrome;
mod column;
mod editing;
mod editor;
mod exporting;
mod finding;
mod following;
mod formula;
mod highlighting;
mod images;
mod instance;
mod lifecycle;
mod menu;
mod mermaid;
mod operations;
mod palette;
mod preferences;
mod profile;
mod project;
mod quit;
mod reader;
mod searching;
mod sidebar;
#[cfg(feature = "smoke")]
mod smoke;
mod svg;
#[cfg(target_os = "macos")]
mod termination;
mod themes;
#[cfg(target_os = "macos")]
mod updater;
mod windows;
mod writing;

use editor::Pane;
use gpui::{prelude::FluentBuilder as _, *};
use gpui_component::{
    ActiveTheme as _, Root, Theme, ThemeMode, h_flex,
    input::InputState,
    resizable::{h_resizable, resizable_panel},
    v_flex,
};
use menu::{Command, Op};
use std::{path::PathBuf, sync::mpsc};
use texodus_core::{
    Id, Stamp, Tabs,
    settings::{Layout, Settings, Theme as Appearance},
};

const NAME: &str = "Texodus";
const APP_ID: &str = "dev.texodus.editor";
// Keep the Rust profile in place across the rebrand.
const PROFILE_DIR: &str = "dev.texodus.native-prototype";

struct Desk {
    tabs: Tabs<Pane>,
    tab_scroll: ScrollHandle,
    sidebar: sidebar::Sidebar,
    palette: Option<palette::Palette>,
    file_prompt: Option<project::FilePrompt>,
    writing: writing::Writing,
    finder: Option<finding::Finder>,
    focus: FocusHandle,
    window_title: String,
    menu_state: Option<Settings>,
    about_window: Option<AnyWindowHandle>,
    settings_window: Option<AnyWindowHandle>,
    prefs: Settings,
    profile: profile::Profile,
    restoring: bool,
    busy: bool,
    discard: Vec<Stamp>,
    /// Images waiting for a new document to be saved.
    pending_images: Vec<images::Source>,
    message: Option<String>,
    checkpoint: Option<Task<()>>,
    job: Option<Task<()>>,
    preview_gate: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Desk {
    fn new(
        prefs: Settings,
        message: Option<String>,
        profile: profile::Profile,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let weak = cx.entity().downgrade();
        w.on_window_should_close(cx, move |w, cx| {
            _ = weak.update(cx, |desk, cx| desk.close(true, w, cx));
            false
        });
        let mut desk = Self {
            tab_scroll: ScrollHandle::new(),
            sidebar: sidebar::Sidebar::default(),
            palette: None,
            file_prompt: None,
            writing: writing::Writing::default(),
            finder: None,
            tabs: Tabs::new(Pane::new("", w, cx)),
            focus: cx.focus_handle(),
            window_title: String::new(),
            menu_state: None,
            about_window: None,
            settings_window: None,
            prefs,
            profile,
            restoring: true,
            busy: false,
            discard: vec![],
            pending_images: vec![],
            message,
            checkpoint: None,
            job: None,
            preview_gate: std::sync::Arc::default(),
        };
        cx.observe_window_appearance(w, |d, w, cx| {
            if d.prefs.theme == Appearance::System {
                d.theme(w, cx);
                d.refresh(cx);
            }
        })
        .detach();
        desk.measure_window(w);
        desk.theme(w, cx);
        desk.activate(desk.tabs.active, w, cx);
        desk
    }
    fn theme(&self, w: &mut Window, cx: &mut App) {
        themes::select(self.prefs.scheme, cx);
        match self.prefs.theme {
            Appearance::System => Theme::sync_system_appearance(Some(w), cx),
            Appearance::Light => Theme::change(ThemeMode::Light, Some(w), cx),
            Appearance::Dark => Theme::change(ThemeMode::Dark, Some(w), cx),
        }
        cx.refresh_windows();
    }
    fn effective_layout(&self) -> Layout {
        if self.writing.focus.is_some() {
            Layout::Editor
        } else {
            self.prefs.layout
        }
    }
    fn document_focus(&self, cx: &App) -> FocusHandle {
        if self.effective_layout() == Layout::Preview {
            self.focus.clone()
        } else {
            self.tabs.current().view.input.focus_handle(cx)
        }
    }
    fn move_target(&self, op: Op) -> Option<Id> {
        let pos = self
            .tabs
            .docs
            .iter()
            .position(|d| d.stamp.id == self.tabs.active)?;
        let offset = if op == Op::MoveLeft { -1 } else { 1 };
        let target = self.tabs.docs.get(pos.checked_add_signed(offset)?)?;
        (self.tabs.docs[pos].pinned == target.pinned).then_some(target.stamp.id)
    }
    fn activate(&mut self, id: Id, w: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.get(id).is_none() {
            return;
        }
        gpui_component::WindowExt::clear_text_selection(w, cx);
        let previous = self.tabs.active;
        if previous != id
            && let Some(old) = self.tabs.get_mut(previous)
        {
            old.view.release_heavy_preview();
        }
        self.tabs.active = id;

        self.tabs.current().view.smart.set(self.prefs.smart_typing);
        if let Some(ix) = self.tabs.docs.iter().position(|doc| doc.stamp.id == id) {
            self.tab_scroll.scroll_to_item(ix);
        }
        self.scan_folder(false, cx);
        self.persist(cx);
        if self.effective_layout() != Layout::Preview {
            self.tabs.get_mut(id).unwrap().view.resume(w, cx);
        }
        self.palette = None;
        self.writing.search = None;
        let focus = self.document_focus(cx);
        w.defer(cx, move |w, cx| focus.focus(w, cx));
        self.refresh(cx);
        cx.notify()
    }
    fn run(&mut self, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        use Op::*;
        if self.palette.is_some() {
            self.close_palette(w, cx);
            if matches!(op, Palette | Close) {
                return;
            }
        }
        let previous = self.prefs;
        match op {
            Focus => self.toggle_focus(w, cx),
            Palette => self.open_palette(w, cx),
            Scheme(scheme) => self.prefs.scheme = scheme,
            About => self.about(w, cx),
            #[cfg(target_os = "macos")]
            CheckUpdates => updater::check(),
            Preferences => self.preferences(w, cx),
            Reopen => self.reopen(w, cx),
            Pin | PinId(_) => {
                let id = if let PinId(id) = op {
                    id
                } else {
                    self.tabs.active
                };
                self.tabs.pin(id);
                self.activate(id, w, cx);
            }
            MoveLeft | MoveRight => {
                let id = self.tabs.active;
                if let Some(target) = self.move_target(op) {
                    self.tabs.move_tab(id, target);
                    self.activate(id, w, cx);
                }
            }
            New => {
                self.tabs.blank(Pane::new("", w, cx));
                self.activate(self.tabs.active, w, cx)
            }
            NewWindow => windows::new(self.prefs, cx),
            QuickOpen => self.open_quick(w, cx),
            Open => self.open(None, w, cx),
            OpenFolder => self.open_folder(w, cx),
            Sidebar | Workspace | Outline => {
                self.leave_focus(w, cx);
                self.toggle_section(op, w, cx);
            }
            Export(format) => self.export_to(format, None, w, cx),
            Save | SaveAs => self.save(op == SaveAs, w, cx),
            Close => self.close(false, w, cx),
            Quit => {
                if windows::any_busy(cx) {
                    self.message =
                        Some("Wait for file operations to finish before quitting".into());
                    cx.notify();
                } else {
                    windows::quit(cx);
                }
            }
            Next | Previous => {
                let len = self.tabs.docs.len();
                let i = self
                    .tabs
                    .docs
                    .iter()
                    .position(|d| d.stamp.id == self.tabs.active)
                    .unwrap();
                self.activate(
                    self.tabs.docs[(i + if op == Next { 1 } else { len - 1 }) % len]
                        .stamp
                        .id,
                    w,
                    cx,
                )
            }
            Find => {
                self.find(w, cx);
                return;
            }
            FindInProject => {
                self.find_in_project(w, cx);
                return;
            }
            Replace => {
                self.replace_panel(w, cx);
                return;
            }
            Format(format) => self.markdown(format, w, cx),
            FindNext | FindPrevious => {
                if self.writing.search.is_none() {
                    self.find(w, cx);
                } else {
                    self.find_next(op == FindPrevious, w, cx);
                }
            }
            Bold => self.format("**", w, cx),
            Italic => self.format("*", w, cx),
            Code => self.format("\u{60}", w, cx),
            Editor => {
                self.leave_focus(w, cx);
                self.prefs.layout = Layout::Editor;
            }
            Split => {
                self.leave_focus(w, cx);
                self.prefs.layout = Layout::Split;
            }
            Preview => {
                self.leave_focus(w, cx);
                self.prefs.layout = Layout::Preview;
            }
            AutoSave => self.prefs.auto_save = !self.prefs.auto_save,
            Restore => self.prefs.restore_session = !self.prefs.restore_session,
            Reload => self.reload(w, cx),
            Sync => self.prefs.sync = !self.prefs.sync,
            Light => self.prefs.theme = Appearance::Light,
            Dark => self.prefs.theme = Appearance::Dark,
            System => self.prefs.theme = Appearance::System,
            Larger => self.prefs.adjust_editor_size(1),
            Smaller => self.prefs.adjust_editor_size(-1),
        }
        self.changed(previous, w, cx);
    }
    fn changed(&mut self, previous: Settings, w: &mut Window, cx: &mut Context<Self>) {
        if previous != self.prefs {
            if self.effective_layout() != Layout::Preview {
                self.tabs
                    .get_mut(self.tabs.active)
                    .unwrap()
                    .view
                    .resume(w, cx);
            }
            if previous.preview_font != self.prefs.preview_font
                || previous.preview_font_size() != self.prefs.preview_font_size()
                || previous.document_width != self.prefs.document_width
                || previous.line_height != self.prefs.line_height
            {
                for doc in &self.tabs.docs {
                    doc.view.scroll.remeasure();
                }
            }
            if previous.theme != self.prefs.theme || previous.scheme != self.prefs.scheme {
                self.theme(w, cx);
                windows::appearance(self.prefs, cx.entity_id(), cx);
                self.refresh(cx);
            }
            if previous.layout != self.prefs.layout {
                self.leave_focus(w, cx);
                self.activate(self.tabs.active, w, cx)
            }
            if previous.smart_typing != self.prefs.smart_typing {
                for doc in &self.tabs.docs {
                    doc.view.smart.set(self.prefs.smart_typing);
                }
            }
            if previous.auto_save != self.prefs.auto_save {
                for (id, _) in self.tabs.paths() {
                    self.schedule(id, w, cx);
                }
            }
            self.persist(cx);
            cx.notify()
        }
    }
    /// Width of the preview column without line numbers. Both columns are wider by their line
    /// numbers, so the text itself has the same width.
    fn column_width(&self) -> Option<Pixels> {
        if let Some(width) = self.writing.resize.and_then(column::Drag::column_width) {
            return self.split_width(Some(px(width as f32)));
        }
        let width = match self.prefs.document_width {
            0 if self.writing.focus.is_some() => Some(px(720.)),
            0 => None,
            width => Some(px(width as f32)),
        };
        self.split_width(width)
    }
    fn split_width(&self, width: Option<Pixels>) -> Option<Pixels> {
        if self.effective_layout() == Layout::Split {
            self.writing.panes.common_width(width)
        } else {
            width
        }
    }
    /// Equal font sizes in Split: the preview keeps the line grid of the editor.
    fn panes_match(&self) -> bool {
        self.effective_layout() == Layout::Split
            && self.prefs.sync
            && self.prefs.size == self.prefs.preview_font_size()
    }
    /// Every source line keeps a row of its own in the preview, as in the editor.
    fn line_grid(&self) -> bool {
        self.prefs.preview_lines || self.panes_match()
    }
    /// Line height in whole physical pixels. The preview rounds it, the editor does not.
    fn leading(&self, size: u8, w: &Window) -> Pixels {
        w.pixel_snap(px(
            f32::from(size) * f32::from(self.prefs.line_height) / 100.
        ))
    }

    fn editor_panel(&self, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        let input = self.tabs.current().view.input.clone();
        let column = div()
            .size_full()
            .when_some(self.column_width(), |column, width| {
                column.max_w(width + self.writing.panes.editor_extra())
            })
            .child(self.editor(w, cx));
        // Input consumes wheel events when it scrolls. Its surrounding margins
        // route unhandled events through the same handler, including sync.
        div()
            .size_full()
            .flex()
            .justify_center()
            .on_scroll_wheel(w.listener_for(&input, InputState::on_scroll_wheel))
            .child(column)
            .into_any_element()
    }
    fn button(
        &self,
        label: &'static str,
        op: Op,
        selected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = cx.theme();
        let hover = t.muted;
        div()
            .id(label)
            .px_2()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .text_sm()
            .when(selected, |b| {
                b.bg(t.muted)
                    .text_color(t.primary)
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .hover(move |b| b.bg(hover))
            .child(label)
            .on_click(cx.listener(move |desk, _, w, cx| desk.run(op, w, cx)))
            .into_any_element()
    }
}
impl Render for Desk {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use Op::*;
        // Overlay and focus mode can change visibility without changing preferences.
        if w.is_window_active() {
            let state = Settings {
                sidebar: self.sidebar_visible(w),
                show_workspace: self.prefs.show_workspace,
                show_outline: self.prefs.show_outline,
                auto_save: self.prefs.auto_save,
                restore_session: self.prefs.restore_session,
                ..Settings::default()
            };
            if self.menu_state != Some(state) {
                menu::install(state, cx);
                self.menu_state = Some(state);
            }
        }
        let modal = self.file_prompt.is_some();
        self.writing.format_bounds = None;
        self.writing.panes.gutter = self.preview_gutter(cx);
        let measured = (self.line_grid(), self.writing.panes.gutter);
        let pane = &mut self.tabs.get_mut(self.tabs.active).unwrap().view;
        if pane.measured != measured {
            // Spacing or width differs, also in blocks that are not visible now.
            pane.measured = measured;
            pane.scroll.remeasure();
        }
        let doc = self.tabs.current();
        let t = cx.theme();
        let (bg, fg, active) = (t.background, t.foreground, t.muted);
        let warning = if t.is_dark() {
            rgb(0x41321f)
        } else {
            rgb(0xfff2da)
        };
        let warning_text = if t.is_dark() {
            rgb(0xffd293)
        } else {
            rgb(0x855014)
        };
        let title = format!(
            "{}{} — {NAME}",
            if doc.unsaved() { "• " } else { "" },
            doc.title()
        );
        if self.window_title != title {
            w.set_window_title(&title);
            self.window_title = title;
        }
        let layout = self.effective_layout();
        let content = match layout {
            Layout::Editor => self.column_panel(self.editor_panel(w, cx), false, cx),
            Layout::Preview => self.column_panel(self.reader(w, cx), true, cx),
            Layout::Split => h_resizable("split")
                .on_resize(cx.listener(
                    |d, state: &Entity<gpui_component::resizable::ResizableState>, _, cx| {
                        d.profile.split = state
                            .read(cx)
                            .sizes()
                            .first()
                            .map(|v| f32::from(*v).round() as i32);
                        d.checkpoint_soon(cx);
                    },
                ))
                .child(
                    resizable_panel()
                        .when_some(self.profile.split, |p, value| {
                            p.size(px(value.clamp(220, 10000) as f32))
                        })
                        .size_range(px(220.)..px(10000.))
                        .child(self.column_panel(self.editor_panel(w, cx), false, cx)),
                )
                .child(
                    resizable_panel()
                        .size_range(px(220.)..px(10000.))
                        .child(self.column_panel(self.reader(w, cx), true, cx)),
                )
                .into_any_element(),
        };
        let overlay = sidebar::narrow(w);
        let panel = self.sidebar_visible(w);
        let body = h_flex()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .when(panel && !overlay, |b| b.child(self.panel(w, cx)))
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .overflow_hidden()
                    .child(content),
            )
            .when(panel && overlay, |b| b.child(self.panel(w, cx)))
            .when(panel, |b| b.child(self.sidebar_handle(w, cx)));
        v_flex()
            .relative()
            .size_full()
            .on_drop(
                cx.listener(|d, paths: &ExternalPaths, w, cx| d.drop_files(paths.paths(), w, cx)),
            )
            .capture_action(cx.listener(|d, _: &gpui_component::input::Paste, w, cx| {
                if d.paste_images(w, cx) {
                    cx.stop_propagation();
                }
            }))
            .track_focus(&self.focus)
            .when(layout == Layout::Preview, |b| {
                b.key_context("TexodusPreview")
            })
            .capture_action(
                cx.listener(|d, _: &gpui_component::input::SelectAll, w, cx| {
                    if d.effective_layout() == Layout::Preview
                        && !gpui_component::WindowExt::focused_input(w, cx)
                            .is_some_and(|input| input.focus_handle(cx).is_focused(w))
                        && d.palette.is_none()
                        && d.file_prompt.is_none()
                    {
                        cx.stop_propagation();
                        d.select_preview(w, cx);
                    }
                }),
            )
            .on_action(cx.listener(|d, _: &gpui_component::input::Copy, w, cx| {
                if d.effective_layout() == Layout::Preview && d.focus.is_focused(w) {
                    reader::copy_preview(
                        gpui_component::WindowExt::selected_text(w, cx)
                            .trim()
                            .to_owned(),
                        cx,
                    );
                } else {
                    cx.propagate();
                }
            }))
            .bg(bg)
            .text_color(fg)
            .text_sm()
            .capture_action(
                cx.listener(move |d, _: &gpui_component::input::Escape, w, cx| {
                    if d.writing.resize.take().is_some() {
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    if modal {
                        cx.stop_propagation();
                        d.close_file_prompt(w, cx);
                        return;
                    }
                    if d.palette.is_none() && !d.tabs.current().view.composing {
                        let finder = d
                            .finder
                            .as_ref()
                            .map(|f| f.input.clone())
                            .filter(|input| input.focus_handle(cx).is_focused(w));
                        let composing = d
                            .writing
                            .search
                            .as_ref()
                            .map(|s| s.input.clone())
                            .into_iter()
                            .chain(finder.clone())
                            .any(|input| {
                                input.update(cx, |s, cx| s.marked_text_range(w, cx).is_some())
                            });
                        if !composing && finder.is_some() {
                            cx.stop_propagation();
                            d.close_finder(w, cx);
                        } else if !composing && d.writing.search.is_some() {
                            cx.stop_propagation();
                            d.close_search(w, cx);
                        } else if d.effective_layout() == Layout::Preview
                            && gpui_component::WindowExt::has_text_selection(w, cx)
                        {
                            cx.stop_propagation();
                            gpui_component::WindowExt::clear_text_selection(w, cx);
                        } else if !composing && d.writing.focus.is_some() {
                            cx.stop_propagation();
                            d.leave_focus(w, cx);
                        }
                    }
                }),
            )
            .on_action(
                cx.listener(|d, _: &gpui_component::input::Undo, w, cx| d.history(false, w, cx)),
            )
            .on_action(
                cx.listener(|d, _: &gpui_component::input::Redo, w, cx| d.history(true, w, cx)),
            )
            .on_action(cx.listener(move |desk, cmd: &Command, w, cx| {
                if modal {
                    match cmd.0 {
                        Close => desk.close_file_prompt(w, cx),
                        Quit => desk.run(Quit, w, cx),
                        _ => cx.stop_propagation(),
                    }
                } else {
                    desk.run(cmd.0, w, cx)
                }
            }))
            .child(self.header(w, cx))
            .when_some(
                doc.external
                    .map(|reason| reason.message().to_string())
                    .or_else(|| doc.save_error.clone()),
                |root, issue| {
                    root.child(
                        h_flex()
                            .px_3()
                            .py_1()
                            .gap_2()
                            .bg(warning)
                            .text_color(warning_text)
                            .flex_shrink_0()
                            .child(div().flex_1().min_w_0().child(issue))
                            .when(doc.external.is_some(), |b| {
                                b.child(self.button("Reload", Reload, false, cx))
                            })
                            .child(self.button("Save As…", SaveAs, false, cx)),
                    )
                },
            )
            .when_some(self.message.clone(), |root, msg| {
                root.child(
                    h_flex()
                        .px_4()
                        .py_1()
                        .gap_2()
                        .bg(active)
                        .flex_shrink_0()
                        .child(div().min_w_0().flex_1().child(msg))
                        .child(
                            div()
                                .id("dismiss-message")
                                .cursor_pointer()
                                .rounded_md()
                                .px_2()
                                .py_1()
                                .hover(move |b| b.bg(bg))
                                .child("Dismiss")
                                .on_click(cx.listener(|d, _, _, cx| {
                                    d.message = None;
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(body)
            .children(self.finder_panel(w, cx))
            .child(self.resize_events(cx))
            .when(self.writing.focus.is_none(), |b| {
                b.child(self.status_bar(cx))
            })
            .when_some(self.palette.as_ref(), |root, p| root.child(p.render(w, cx)))
            .when(modal, |root| root.child(self.render_file_prompt(cx)))
    }
}
fn lock_profile(root: &std::path::Path) -> std::io::Result<std::fs::File> {
    std::fs::create_dir_all(root)?;
    let lock = std::fs::File::options()
        .create(true)
        .append(true)
        .open(root.join(".profile.lock"))?;
    lock.try_lock().map_err(|error| match error {
        std::fs::TryLockError::WouldBlock => std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "This profile is already open in another Texodus process.",
        ),
        std::fs::TryLockError::Error(e) => e,
    })?;
    Ok(lock)
}

/// Ask the running app to open the file, or just to come forward.
fn forward(root: &std::path::Path, path: Option<&std::path::Path>) -> bool {
    // The other process has its own working directory.
    let paths = path
        .map(|p| std::path::absolute(p).unwrap_or_else(|_| p.to_owned()))
        .into_iter()
        .collect::<Vec<_>>();
    texodus_core::handoff::send(root, &paths, std::time::Duration::from_secs(5)).unwrap_or_else(
        |error| {
            eprintln!("Cannot reach the running Texodus · {error}");
            false
        },
    )
}

fn main() {
    let initial = std::env::args_os().nth(1).map(PathBuf::from);
    let smoke =
        cfg!(feature = "smoke") && initial.as_deref() == Some(std::path::Path::new("--smoke"));
    let Some(root) = dirs::config_dir().map(|dir| dir.join(PROFILE_DIR)) else {
        return;
    };
    let root = if smoke {
        std::env::temp_dir().join(format!("texodus-smoke-{}", std::process::id()))
    } else {
        std::env::var_os("TEXODUS_NATIVE_CONFIG_DIR")
            .map(PathBuf::from)
            .unwrap_or(root)
    };
    let _profile_lock = match lock_profile(&root) {
        Ok(lock) => lock,
        Err(error) => {
            if !smoke
                && error.kind() == std::io::ErrorKind::WouldBlock
                && forward(&root, initial.as_deref())
            {
                return;
            }
            let message = format!("Cannot open {}\n{error}", root.display());
            eprintln!("{message}");
            if !smoke {
                rfd::MessageDialog::new()
                    .set_title("Texodus")
                    .set_description(message)
                    .set_level(rfd::MessageLevel::Error)
                    .show();
            }
            return;
        }
    };
    let (prefs, warning) = if smoke {
        (Settings::default(), None)
    } else {
        Settings::load(&root.join("settings.json"))
    };
    let (open_tx, open_rx) = async_channel::unbounded::<Vec<PathBuf>>();
    if !smoke && let Err(error) = instance::listen(&root, open_tx.clone()) {
        eprintln!("Cannot accept files from later launches · {error}");
    }
    let app = gpui_platform::application()
        .with_assets(chrome::Assets)
        .with_quit_mode(QuitMode::LastWindowClosed);
    app.on_open_urls(move |urls| {
        let paths = urls
            .iter()
            .filter_map(|s| texodus_core::workspace::file_url(s))
            .collect();
        _ = open_tx.try_send(paths);
    });
    app.on_reopen(|cx| {
        if cx.has_global::<windows::Windows>() {
            windows::external(vec![], cx);
        }
    });
    app.run(move |cx| {
        gpui_component::init(cx);
        highlighting::init();
        themes::init(cx);
        #[cfg(target_os = "macos")]
        let warning = if smoke {
            warning
        } else {
            updater::start(cx).or(warning)
        };
        menu::bind(cx);
        menu::install(prefs, cx);
        windows::init(root, smoke, cx);
        #[cfg(target_os = "macos")]
        termination::start(cx);
        cx.set_global(reader::Images::default());
        cx.set_global(reader::InlineImages::default());
        cx.set_global(gpui_component::text::InlineImageMetricsHandler(
            |url, cx| {
                let d = cx.global::<reader::InlineImages>().0.get(url)?.upgrade()?;
                Some(d.inline.as_ref()?.metrics)
            },
        ));
        cx.set_global(gpui_component::text::ImageHandler(std::sync::Arc::new(
            |url, cx| {
                cx.global::<reader::Images>()
                    .0
                    .get(url)
                    .and_then(std::sync::Weak::upgrade)
                    .or_else(|| {
                        Some(
                            cx.global::<reader::InlineImages>()
                                .0
                                .get(url)?
                                .upgrade()?
                                .image
                                .clone(),
                        )
                    })
            },
        )));
        cx.set_global(gpui_component::text::LinkHandler(std::rc::Rc::new(
            |url, w, cx| {
                if let Some(slug) = url.strip_prefix('#') {
                    windows::anchor(slug, w, cx);
                    true
                } else {
                    texodus_core::preview::link(url).is_none()
                }
            },
        )));
        if !smoke {
            cx.activate(true);
        }
        windows::launch(prefs, warning, if smoke { None } else { initial }, cx);
        cx.spawn(async move |cx| {
            while let Ok(paths) = open_rx.recv().await {
                cx.update(|cx| windows::external(paths, cx));
            }
        })
        .detach();
    });
}

// Exercise the dependency-private timer implementation from this workspace's test target.
// The same file is compiled into the patched GPUI Component used by the application.
#[cfg(test)]
#[allow(dead_code)]
#[path = "../../../vendor/gpui-component/crates/ui/src/input/blink_cursor.rs"]
mod cursor_lifecycle_tests;
