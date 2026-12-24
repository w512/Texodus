use super::*;
use gpui_component::{
    input::{Rope, RopeExt as _, TypingEdit},
    tooltip::Tooltip,
};
use std::ops::Range;
use texodus_core::markdown::{self, Edit, Format};

pub(super) fn pair_input(text: &Rope, range: Range<usize>, key: &str) -> Option<TypingEdit> {
    let key = key.chars().next()?;
    if !"()[]{}\"'".contains(key) {
        return None;
    }
    let before = text.chars_at(range.start).prev();
    let after = text.slice(range.end..).chars().next();
    let body = text.slice(range.clone()).to_string();
    let (insert, a, b, skip) = markdown::pair(before, after, &body, key)?;
    let start = range.start;
    Some(TypingEdit {
        range: if skip { start..start } else { range },
        text: insert,
        selection: start + a..start + b,
    })
}
impl Desk {
    pub(super) fn apply_edit(&mut self, edit: Edit, w: &mut Window, cx: &mut Context<Self>) {
        self.tabs.current().view.input.update(cx, |state, cx| {
            state.replace_transaction(edit.range, &edit.text, edit.selection, w, cx);
        });
    }
    pub(super) fn markdown(&mut self, format: Format, w: &mut Window, cx: &mut Context<Self>) {
        if self.effective_layout() == Layout::Preview {
            return;
        }
        let input = self.tabs.current().view.input.clone();
        if input.update(cx, |s, cx| s.marked_text_range(w, cx).is_some()) {
            return;
        }
        let state = input.read(cx);
        if let Some(edit) = markdown::format(&state.value(), state.selected_range(), format) {
            self.apply_edit(edit, w, cx)
        } else if format == Format::Toc {
            self.message = Some("No headings available for a table of contents".into());
            cx.notify();
        }
    }
    pub(super) fn smart_input(
        &mut self,
        key: &str,
        shift: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.prefs.smart_typing {
            return;
        }
        let input = self.tabs.current().view.input.clone();
        if !input.focus_handle(cx).is_focused(w)
            || input.update(cx, |s, cx| s.marked_text_range(w, cx).is_some())
        {
            return;
        }
        let state = input.read(cx);
        let range = state.selected_range();
        let edit = match key {
            "enter" if !shift => markdown::enter(&state.value(), range),
            "tab" => {
                let text = state.value();
                if markdown::fenced(&text, range.start) {
                    None
                } else {
                    markdown::format(
                        &text,
                        range,
                        if shift {
                            Format::Outdent
                        } else {
                            Format::Indent
                        },
                    )
                }
            }
            "backspace" if range.is_empty() && !shift => {
                let before = state.text().chars_at(range.start).prev();
                let after = state.text().slice(range.end..).chars().next();
                if matches!(
                    (before, after),
                    (Some('('), Some(')'))
                        | (Some('['), Some(']'))
                        | (Some('{'), Some('}'))
                        | (Some('"'), Some('"'))
                        | (Some('\''), Some('\''))
                ) {
                    let start = range.start - before.unwrap().len_utf8();
                    Some(Edit {
                        range: start..range.start + after.unwrap().len_utf8(),
                        text: String::new(),
                        selection: start..start,
                    })
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(edit) = edit {
            cx.stop_propagation();
            self.apply_edit(edit, w, cx);
        }
    }
    pub(super) fn color_samples(&self, w: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let doc = self.tabs.current();
        let (_, index) = doc
            .view
            .index
            .as_ref()
            .filter(|(stamp, _)| *stamp == doc.stamp)?;
        let area = self.writing.editor_bounds?;
        if !doc.view.input.focus_handle(cx).is_focused(w) && self.palette.is_some() {
            return None;
        }
        let state = doc.view.input.read(cx);
        let mut overlay = div().absolute().inset_0();
        let mut rows = std::collections::HashSet::new();
        for (i, color) in index.colors.iter().enumerate() {
            let Some(bounds) = state.range_to_bounds(&color.range) else {
                continue;
            };
            let y = bounds.top() - area.top() + px(4.);
            if y < px(0.) || y > area.size.height - px(12.) || !rows.insert(f32::from(y) as i32) {
                continue;
            }
            let label = color.literal.clone();
            overlay = overlay.child(
                div()
                    .id(("hex", i))
                    .absolute()
                    .right(px(5.))
                    .top(y)
                    .size(px(10.))
                    .rounded_sm()
                    .bg(rgba(color.rgba))
                    .border_1()
                    .border_color(cx.theme().border)
                    .tooltip(move |w, cx| Tooltip::new(label.clone()).build(w, cx)),
            );
            if rows.len() >= 64 {
                break;
            }
        }
        Some(overlay.into_any_element())
    }
    pub(super) fn jump_slug(&mut self, slug: &str, w: &mut Window, cx: &mut Context<Self>) {
        let slug = texodus_core::markdown::decode_anchor(slug);
        if let Some(byte) = self.tabs.current().view.page.model.anchor_byte(&slug) {
            self.navigate_byte(self.tabs.current().stamp, byte, w, cx);
        }
    }
    pub(super) fn navigate_byte(
        &mut self,
        stamp: Stamp,
        byte: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.current().stamp != stamp {
            return;
        }
        let doc = self.tabs.current();
        let visible = doc.view.rendered == Some(stamp)
            && doc
                .view
                .page
                .model
                .blocks
                .iter()
                .any(|b| b.bytes.contains(&byte));
        if self.effective_layout() == Layout::Preview && !visible {
            self.run(Op::Editor, w, cx);
        }
        let input = self.tabs.current().view.input.clone();
        if self.effective_layout() != Layout::Preview {
            if input.update(cx, |state, cx| state.marked_text_range(w, cx).is_some()) {
                return;
            }
            let row = input.read(cx).text().offset_to_position(byte).line;
            let caret = input.read(cx).text().line_start_offset(row as usize);
            let pane = &mut self.tabs.get_mut(stamp.id).unwrap().view;
            pane.preview_drives = true;
            pane.follow = None;
            pane.navigation_cursor = Some(caret);
            input.update(cx, |state, cx| {
                state.set_cursor_position(gpui_component::input::Position::new(row, 0), w, cx);
                state.reveal_byte_at_top(byte, cx);
            });
        }
        let doc = self.tabs.current();
        if self.effective_layout() != Layout::Editor && visible {
            doc.view.scroll.scroll_to(ListOffset {
                item_ix: doc.view.page.model.anchor(byte),
                offset_in_item: px(0.),
            });
        }
        self.sidebar.overlay = false;
        let focus = self.document_focus(cx);
        w.defer(cx, move |w, cx| focus.focus(w, cx));
        cx.notify();
    }
    pub(super) fn history(&mut self, redo: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() || self.file_prompt.is_some() {
            return;
        }
        let input = self.tabs.current().view.input.clone();
        if input.update(cx, |state, cx| state.marked_text_range(w, cx).is_some()) {
            return;
        }
        let preview = self.effective_layout() == Layout::Preview;
        let selection = input.read(cx).selected_range();
        let before = input.read(cx).text().clone();
        if preview {
            let pane = &mut self.tabs.get_mut(self.tabs.active).unwrap().view;
            pane.preview_drives = true;
            pane.keep_preview_change = true;
        }
        input.update(cx, |state, cx| {
            if redo {
                state.redo(&gpui_component::input::Redo, w, cx)
            } else {
                state.undo(&gpui_component::input::Undo, w, cx)
            }
            if preview {
                state.set_selection(selection, w, cx);
            }
        });
        if preview && input.read(cx).text() == &before {
            self.tabs
                .get_mut(self.tabs.active)
                .unwrap()
                .view
                .keep_preview_change = false;
        }
        let focus = self.document_focus(cx);
        w.defer(cx, move |w, cx| focus.focus(w, cx));
    }
}
