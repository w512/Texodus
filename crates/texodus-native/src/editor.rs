use super::*;
use gpui_component::{
    ElementExt as _,
    highlighter::Language,
    input::{Input, InputEvent, RopeExt},
};
use std::rc::Rc;
use texodus_core::session::Position as Saved;

pub(super) struct Pane {
    pub input: Entity<InputState>,
    pub smart: Rc<std::cell::Cell<bool>>,
    pub timer: Option<Task<()>>,
    pub pending_editor: Option<Saved>,
    pub pending_preview: Option<ListOffset>,
    pub scroll: ListState,
    pub page: std::sync::Arc<reader::Page>,
    pub rendered: Option<Stamp>,
    pub index: Option<(Stamp, texodus_core::outline::Index)>,
    top: Option<(usize, i32)>,
    pub(super) preview_drives: bool,
    pub(super) keep_preview_change: bool,
    pub(super) navigation_cursor: Option<usize>,
    cursor: (u32, u32),
    pub(super) composing: bool,
    last_position: Option<(u64, usize)>,
    last_overlay: Option<(std::ops::Range<usize>, Point<Pixels>, bool)>,
    _subscriptions: [Subscription; 2],
}
impl Pane {
    pub fn new(source: &str, w: &mut Window, cx: &mut Context<Desk>) -> Self {
        let smart = Rc::new(std::cell::Cell::new(true));
        let enabled = smart.clone();
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .code_editor(Language::Markdown)
                .typing_transform(move |text, range, key| {
                    if enabled.get() {
                        editing::pair_input(text, range, key)
                    } else {
                        None
                    }
                })
                .soft_wrap(true)
                .line_number(true)
                .searchable(true)
                .placeholder("Write Markdown…")
                .default_value(source.to_owned())
        });
        let changes = cx.subscribe_in(&input, w, |desk, input, event: &InputEvent, w, cx| {
            if matches!(event, InputEvent::Scroll) {
                if let Some(doc) = desk.tabs.docs.iter_mut().find(|d| &d.view.input == input) {
                    doc.view.preview_drives = false;
                    doc.view.navigation_cursor = None;
                }
                let id = desk.tabs.active;
                desk.sync(id, cx);
            }
            if matches!(event, InputEvent::Change)
                && let Some(doc) = desk.tabs.docs.iter_mut().find(|d| &d.view.input == input)
            {
                if doc.view.keep_preview_change {
                    doc.view.keep_preview_change = false;
                } else {
                    doc.view.preview_drives = false;
                }
                let was_dirty = doc.dirty();
                doc.change_chunks(input.read(cx).text().chunks());
                let reverted = was_dirty && !doc.unsaved();
                let id = doc.stamp.id;
                if id == desk.tabs.active && desk.effective_layout() == Layout::Preview {
                    gpui_component::WindowExt::clear_text_selection(w, cx);
                }
                if reverted {
                    desk.persist(cx);
                }
                desk.schedule(id, w, cx);
                if id == desk.tabs.active {
                    desk.refresh(cx)
                }
                if desk.writing.search.is_some() {
                    desk.search_matches(w, cx);
                }
                cx.notify()
            }
        });
        let movement = cx.observe_in(&input, w, |desk, input, w, cx| {
            // Kit can mark or cancel text without sending InputEvent::Change.
            // Account for it before a delayed open/restore can replace the buffer.
            if let Some(doc) = desk.tabs.docs.iter_mut().find(|d| d.view.input == input) {
                let marked = input.update(cx, |state, cx| state.marked_text_range(w, cx).is_some());
                if marked || doc.view.composing {
                    doc.view.composing = marked;
                    doc.change_chunks(input.read(cx).text().chunks());
                    let id = doc.stamp.id;
                    desk.schedule(id, w, cx);
                    if !marked && id == desk.tabs.active {
                        desk.refresh(cx)
                    }
                    cx.notify();
                }
            }
            let active = desk.tabs.active;
            let doc = desk.tabs.get_mut(active).unwrap();
            if doc.view.input != input {
                return;
            }
            let state = input.read(cx);
            let overlay = (
                state.selected_range(),
                state.scroll_offset(),
                state.focus_handle(cx).is_focused(w),
            );
            let moved = doc.view.last_overlay.as_ref() != Some(&overlay);
            if moved {
                doc.view.last_overlay = Some(overlay);
                cx.notify();
            }
            let state = input.read(cx);
            let key = (doc.stamp.revision, state.cursor());
            if doc.view.last_position != Some(key) {
                if doc
                    .view
                    .last_position
                    .is_some_and(|(_, cursor)| cursor != state.cursor())
                    && doc.view.navigation_cursor.take() != Some(state.cursor())
                {
                    doc.view.preview_drives = false;
                }
                doc.view.last_position = Some(key);
                let pos = state.cursor_position();
                if doc.view.cursor != (pos.line, pos.character) {
                    doc.view.cursor = (pos.line, pos.character);
                    cx.notify();
                }
            }
            // Map the actual offset instead of reading the preceding frame's overscan range.
            if desk.writing.focus.is_none()
                && desk.prefs.sync
                && desk.prefs.layout == Layout::Split
                && !doc.view.page.model.blocks.is_empty()
            {
                desk.sync(active, cx);
            }
            if moved {
                desk.checkpoint_soon(cx);
            }
        });
        let scroll = ListState::new(0, ListAlignment::Top, px(300.));
        let weak = cx.weak_entity();
        let owner = input.downgrade();
        scroll.set_scroll_handler(move |_, w, cx| {
            let weak = weak.clone();
            let owner = owner.clone();
            w.defer(cx, move |w, cx| {
                if let Some(owner) = owner.upgrade() {
                    _ = weak.update(cx, |d, cx| d.preview_scrolled(&owner, w, cx));
                }
            });
        });
        Self {
            input,
            smart,
            timer: None,
            pending_editor: None,
            pending_preview: None,
            scroll,
            page: std::sync::Arc::default(),
            rendered: None,
            index: None,
            top: None,
            preview_drives: false,
            keep_preview_change: false,
            navigation_cursor: None,
            cursor: (0, 0),
            composing: false,
            last_position: None,
            last_overlay: None,
            _subscriptions: [changes, movement],
        }
    }
    pub fn position(&self, cx: &App) -> Saved {
        let state = self.input.read(cx);
        let point = state.scroll_offset();
        let top = self
            .pending_preview
            .unwrap_or_else(|| self.scroll.logical_scroll_top());
        let mut pos = self.pending_editor.clone().unwrap_or_else(|| Saved {
            selection: state.selected_range(),
            x: f32::from(point.x).round() as i32,
            y: f32::from(point.y).round() as i32,
            ..Default::default()
        });
        pos.block = top.item_ix;
        pos.offset = f32::from(top.offset_in_item).round() as i32;
        pos
    }
    pub fn resume(&mut self, w: &mut Window, cx: &mut Context<Desk>) {
        if let Some(pos) = self.pending_editor.take() {
            self.input.update(cx, |s, cx| {
                s.set_selection(pos.selection, w, cx);
                s.set_scroll_offset(point(px(pos.x as f32), px(pos.y as f32)), cx);
            });
        }
    }
    pub fn status(&self) -> String {
        format!("Ln {}, Col {}", self.cursor.0 + 1, self.cursor.1 + 1)
    }
}
impl Desk {
    pub(super) fn sync(&mut self, id: Id, cx: &mut Context<Self>) {
        if self.tabs.active != id || !self.prefs.sync || self.effective_layout() != Layout::Split {
            return;
        }
        let doc = self.tabs.get_mut(id).unwrap();
        let pane = &mut doc.view;
        if pane.preview_drives
            || pane.rendered != Some(doc.stamp)
            || pane.page.model.blocks.is_empty()
        {
            return;
        }
        let state = pane.input.read(cx);
        let Some(row) = state.scroll_top_row() else {
            return;
        };
        let key = (row, f32::from(state.scroll_offset().y).round() as i32);
        if pane.top == Some(key) {
            return;
        }
        pane.top = Some(key);
        let byte = state.text().line_start_offset(row);
        let ix = pane.page.model.anchor(byte);
        let block = &pane.page.model.blocks[ix];
        let first = state.text().offset_to_position(block.bytes.start).line as usize;
        let last = state.text().offset_to_position(block.bytes.end).line as usize;
        let fraction =
            (row.saturating_sub(first) as f32 / (last - first).max(1) as f32).clamp(0., 0.99);
        let height = pane
            .scroll
            .bounds_for_item(ix)
            .map(|b| b.size.height)
            .unwrap_or(px(0.));
        pane.scroll.scroll_to(ListOffset {
            item_ix: ix,
            offset_in_item: height * fraction,
        });
        cx.notify();
    }
    pub(super) fn preview_scrolled(
        &mut self,
        owner: &Entity<InputState>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.checkpoint_soon(cx);
        if !self.prefs.sync || self.effective_layout() != Layout::Split {
            return;
        }
        let doc = self.tabs.current();
        if &doc.view.input != owner || doc.view.rendered != Some(doc.stamp) {
            return;
        }
        let pane = &doc.view;
        let top = pane.scroll.logical_scroll_top();
        let Some(block) = pane.page.model.blocks.get(top.item_ix) else {
            return;
        };
        let height = pane
            .scroll
            .bounds_for_item(top.item_ix)
            .map(|b| f32::from(b.size.height))
            .unwrap_or(1.)
            .max(1.);
        let fraction = (f32::from(top.offset_in_item) / height).clamp(0., 0.99);
        let state = owner.read(cx);
        let first = state.text().offset_to_position(block.bytes.start).line as usize;
        let last = state.text().offset_to_position(block.bytes.end).line as usize;
        let row = first + ((last - first) as f32 * fraction) as usize;
        let byte = state.text().line_start_offset(row);
        self.tabs
            .get_mut(self.tabs.active)
            .unwrap()
            .view
            .preview_drives = true;
        owner.update(cx, |state, cx| state.reveal_byte_at_top(byte, cx));
        cx.notify();
    }
    pub(super) fn format(&mut self, marker: &str, w: &mut Window, cx: &mut Context<Self>) {
        let format = match marker {
            "**" => texodus_core::markdown::Format::Bold,
            "*" => texodus_core::markdown::Format::Italic,
            _ => texodus_core::markdown::Format::Code,
        };
        self.markdown(format, w, cx);
    }
    pub(super) fn editor(&self, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        let doc = self.tabs.current();
        div()
            .relative()
            .on_prepaint({
                let desk = cx.entity();
                move |bounds, _, cx| {
                    desk.update(cx, |d, _| d.writing.editor_bounds = Some(bounds));
                }
            })
            .size_full()
            .overflow_hidden()
            .bg(cx.theme().background)
            .pt(px(12.))
            .child(
                Input::new(&doc.view.input)
                    .context_menu(|m, _, _| {
                        let mut format = gpui_component::native_menu::NativeMenu::new();
                        for (name, command) in menu::formats() {
                            format = format.menu(name, Box::new(Command(menu::format_op(command))));
                        }
                        m.menu("Undo", Box::new(gpui_component::input::Undo))
                            .menu("Redo", Box::new(gpui_component::input::Redo))
                            .separator()
                            .menu("Cut", Box::new(gpui_component::input::Cut))
                            .menu("Copy", Box::new(gpui_component::input::Copy))
                            .menu("Paste", Box::new(gpui_component::input::Paste))
                            .menu("Select All", Box::new(gpui_component::input::SelectAll))
                            .separator()
                            .menu("Bold", Box::new(Command(Op::Bold)))
                            .menu("Italic", Box::new(Command(Op::Italic)))
                            .menu("Inline Code", Box::new(Command(Op::Code)))
                            .submenu("Format", format)
                    })
                    .size_full()
                    .p_0()
                    .pr(px(20.))
                    .border_0()
                    .focus_bordered(false)
                    .font_family(themes::font(self.prefs.editor_font, cx))
                    .text_size(px(f32::from(self.prefs.size)))
                    .line_height(relative(f32::from(self.prefs.line_height) / 100.)),
            )
            .capture_action(
                cx.listener(|d, action: &gpui_component::input::Enter, w, cx| {
                    if !action.secondary {
                        d.smart_input("enter", action.shift, w, cx);
                    }
                }),
            )
            .capture_action(
                cx.listener(|d, _: &gpui_component::input::IndentInline, w, cx| {
                    d.smart_input("tab", false, w, cx)
                }),
            )
            .capture_action(
                cx.listener(|d, _: &gpui_component::input::OutdentInline, w, cx| {
                    d.smart_input("tab", true, w, cx)
                }),
            )
            .capture_action(
                cx.listener(|d, _: &gpui_component::input::Backspace, w, cx| {
                    d.smart_input("backspace", false, w, cx)
                }),
            )
            .capture_any_mouse_down(cx.listener(|d, _, _, _| {
                let pane = &mut d.tabs.get_mut(d.tabs.active).unwrap().view;
                pane.preview_drives = false;
                pane.navigation_cursor = None;
            }))
            .when_some(self.color_samples(w, cx), |b, colors| b.child(colors))
            .when_some(self.format_bar(w, cx), |b, bar| b.child(bar))
            .when_some(self.search_bar(false, cx), |b, bar| b.child(bar))
            .into_any_element()
    }
}
