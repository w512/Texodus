use super::*;
use gpui_component::{
    button::{Button, ButtonVariants},
    input::Input,
};
use std::path::Path;
use texodus_core::{sync::External, workspace};

#[derive(Clone, Copy)]
pub(super) enum Edit {
    File,
    Folder,
    Rename,
}
impl Desk {
    pub(super) fn project_dialog(
        &mut self,
        path: PathBuf,
        edit: Edit,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let parent = if matches!(edit, Edit::Rename) {
            path.parent().map(PathBuf::from)
        } else if path.is_dir() {
            Some(path.clone())
        } else {
            path.parent().map(PathBuf::from)
        };
        let Some(parent) = parent else { return };
        if matches!(edit, Edit::Rename) && self.sidebar.root.as_ref() == Some(&path) {
            self.message = Some(
                "Move or rename the workspace folder from its parent in the file manager".into(),
            );
            cx.notify();
            return;
        }
        let title = match edit {
            Edit::File => "New File",
            Edit::Folder => "New Folder",
            Edit::Rename => "Rename",
        };
        let initial = if matches!(edit, Edit::Rename) {
            path.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string()
        } else {
            String::new()
        };
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Name")
                .default_value(initial)
        });
        self.file_prompt = Some(FilePrompt {
            input: input.clone(),
            edit,
            path,
            parent,
            title,
            error: None,
        });
        input.focus_handle(cx).focus(w, cx);
        cx.notify();
    }
    pub(super) fn close_file_prompt(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.file_prompt = None;
        self.document_focus(cx).focus(w, cx);
        cx.notify();
    }
    fn confirm_file_prompt(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(prompt) = &mut self.file_prompt else {
            return;
        };
        let mut name = prompt.input.read(cx).value().trim().to_string();
        if matches!(prompt.edit, Edit::File)
            && Path::new(&name).extension().is_none()
            && !name.is_empty()
        {
            name.push_str(".md");
        }
        let destination = match workspace::child(&prompt.parent, &name) {
            Ok(path) => path,
            Err(error) => {
                prompt.error = Some(error.to_string());
                cx.notify();
                return;
            }
        };
        let change = match prompt.edit {
            Edit::Rename => Change::Move(prompt.path.clone(), destination),
            Edit::File => Change::Create(prompt.parent.clone(), name, false),
            Edit::Folder => Change::Create(prompt.parent.clone(), name, true),
        };
        self.close_file_prompt(w, cx);
        self.change_files(change, w, cx);
    }
    pub(super) fn render_file_prompt(&self, cx: &Context<Self>) -> AnyElement {
        let Some(prompt) = &self.file_prompt else {
            return div().into_any_element();
        };
        let t = cx.theme();
        let panel = v_flex()
            .w(px(448.))
            .p_4()
            .gap_3()
            .bg(t.background)
            .text_color(t.foreground)
            .border_1()
            .border_color(t.border)
            .rounded_lg()
            .shadow_lg()
            .occlude()
            .capture_action(cx.listener(|d, _: &gpui_component::input::Enter, w, cx| {
                if d.file_prompt.as_ref().is_some_and(|p| {
                    p.input
                        .update(cx, |s, cx| s.marked_text_range(w, cx).is_some())
                }) {
                    return;
                }
                cx.stop_propagation();
                d.confirm_file_prompt(w, cx);
            }))
            .on_mouse_down_out(cx.listener(|d, _, w, cx| {
                cx.stop_propagation();
                d.close_file_prompt(w, cx)
            }))
            .child(
                div()
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(prompt.title),
            )
            .child(Input::new(&prompt.input))
            .when_some(prompt.error.clone(), |b, error| {
                b.child(div().text_sm().text_color(rgb(0xd38a29)).child(error))
            })
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("cancel-project-edit")
                            .label("Cancel")
                            .on_click(cx.listener(|d, _, w, cx| d.close_file_prompt(w, cx))),
                    )
                    .child(
                        Button::new("confirm-project-edit")
                            .primary()
                            .label(if matches!(prompt.edit, Edit::Rename) {
                                "Rename"
                            } else {
                                "Create"
                            })
                            .on_click(cx.listener(|d, _, w, cx| d.confirm_file_prompt(w, cx))),
                    ),
            );
        div()
            .absolute()
            .inset_0()
            .bg(rgba(0x00000055))
            .flex()
            .items_start()
            .justify_center()
            .pt(px(78.))
            .occlude()
            .child(panel)
            .into_any_element()
    }
    pub(super) fn move_to(&mut self, path: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(w, async move |this, cx| {
            let Some(folder) = rfd::AsyncFileDialog::new()
                .set_title("Move to folder")
                .pick_folder()
                .await
            else {
                return;
            };
            let target = folder.path().join(path.file_name().unwrap_or_default());
            _ = this.update_in(cx, |d, w, cx| {
                d.change_files(Change::Move(path, target), w, cx)
            });
        })
        .detach();
    }
    pub(super) fn trash_entry(&mut self, path: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar.root.as_ref() == Some(&path) {
            self.message =
                Some("The workspace root cannot be moved to Trash from this window".into());
            cx.notify();
            return;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let reply = w.prompt(
            PromptLevel::Warning,
            &format!("Move “{name}” to Trash?"),
            Some("Open documents will remain available in their tabs. Unsaved text will be kept."),
            &["Move to Trash", "Cancel"],
            cx,
        );
        cx.spawn_in(w, async move |this, cx| {
            if reply.await == Ok(0) {
                _ = this.update_in(cx, |d, w, cx| d.change_files(Change::Trash(path), w, cx));
            }
        })
        .detach();
    }
    pub(super) fn change_files(&mut self, change: Change, w: &mut Window, cx: &mut Context<Self>) {
        if windows::any_busy(cx) {
            self.message = Some("Wait for file operations to finish, then retry".into());
            cx.notify();
            return;
        }
        if let Change::Move(from, _) | Change::Trash(from) = &change
            && self.sidebar.root.as_ref() == Some(from)
        {
            self.message = Some("Use the file manager to move the workspace root".into());
            cx.notify();
            return;
        }
        if !self.begin(cx) {
            return;
        }
        windows::mutation(true, cx);
        let source = match &change {
            Change::Move(a, _) | Change::Trash(a) => Some(a.clone()),
            _ => None,
        };
        let destination = match &change {
            Change::Move(_, b) => Some(b.clone()),
            _ => None,
        };
        cx.spawn_in(w, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    match change {
                        Change::Create(parent, name, folder) => {
                            workspace::create(&parent, &name, folder).map(|p| Some((p, !folder)))
                        }
                        Change::Move(from, to) => workspace::move_entry(&from, &to).map(|_| None),
                        Change::Trash(path) => workspace::recycle(&path).map(|_| None),
                    }
                })
                .await;
            _ = this.update_in(cx, |d, w, cx| {
                windows::mutation(false, cx);
                d.end(None, cx);
                match result {
                    Ok(created) => {
                        if let Some(from) = source {
                            d.retarget(&from, destination.as_deref(), w, cx);
                            windows::broadcast_paths(from, destination, cx.entity_id(), cx);
                        }
                        if let Some((path, file)) = created {
                            if let Some(parent) = path.parent() {
                                d.sidebar.expanded.insert(parent.to_owned());
                            }
                            d.sidebar.selected = Some(path.clone());
                            if file {
                                d.open(Some(path), w, cx);
                            }
                        }
                        d.scan_folder(true, cx);
                        d.persist(cx);
                    }
                    Err(e) => {
                        d.message = Some(format!("File operation failed · {e}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
    pub(super) fn retarget(
        &mut self,
        from: &Path,
        to: Option<&Path>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tabs.remap_closed(from, to);
        for doc in &mut self.tabs.docs {
            if let Some(disk) = &mut doc.disk
                && let Ok(suffix) = disk.path.strip_prefix(from)
            {
                doc.view.timer = None;
                if let Some(to) = to {
                    disk.path = if suffix.as_os_str().is_empty() {
                        to.to_owned()
                    } else {
                        to.join(suffix)
                    };
                    doc.view.rendered = None;
                } else {
                    doc.external = Some(External::Missing);
                }
            }
        }
        let mut state = self.sidebar.snapshot();
        if let Some(to) = to {
            state.moved(from, to);
        } else {
            state.recent.retain(|p| !p.starts_with(from));
            state.expanded.retain(|p| !p.starts_with(from));
            if state.selected.as_ref().is_some_and(|p| p.starts_with(from)) {
                state.selected = None;
            }
        }
        self.sidebar = sidebar::Sidebar::restore(state);
        self.scan_folder(true, cx);
        self.refresh(cx);
        self.persist(cx);
        for (id, _) in self.tabs.paths() {
            self.schedule(id, w, cx);
        }
        cx.notify();
    }
    pub(super) fn open_many(
        &mut self,
        paths: Vec<PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(w, async move |this, cx| {
            for path in paths {
                loop {
                    let Ok(busy) = this.update_in(cx, |d, _, _| d.busy) else {
                        return;
                    };
                    if !busy {
                        break;
                    }
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(100))
                        .await;
                }
                _ = this.update_in(cx, |d, w, cx| {
                    if path.is_dir() {
                        d.set_project(path, w, cx)
                    } else {
                        d.open(Some(path), w, cx)
                    }
                });
            }
        })
        .detach();
    }
}
pub(super) enum Change {
    Create(PathBuf, String, bool),
    Move(PathBuf, PathBuf),
    Trash(PathBuf),
}
#[derive(Clone)]
pub(super) struct Drag {
    pub path: PathBuf,
}
impl Render for Drag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_2()
            .rounded_md()
            .shadow_md()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                self.path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string(),
            )
    }
}

pub(super) struct FilePrompt {
    input: Entity<InputState>,
    edit: Edit,
    path: PathBuf,
    parent: PathBuf,
    title: &'static str,
    error: Option<String>,
}
