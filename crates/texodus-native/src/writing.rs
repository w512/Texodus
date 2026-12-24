use super::*;
use gpui_component::{ElementExt as _, tooltip::Tooltip};

#[derive(Default)]
pub(super) struct Writing {
    pub resize: Option<column::Drag>,
    pub focus: Option<Vec<SavedPosition>>,
    pub search: Option<crate::searching::Search>,
    pub editor_bounds: Option<Bounds<Pixels>>,
    pub panes: column::Panes,
    pub format_bounds: Option<Bounds<Pixels>>,
}
pub(super) struct SavedPosition {
    id: Id,
    editor: Point<Pixels>,
    preview: ListOffset,
}
impl Desk {
    pub(super) fn toggle_focus(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.writing.focus.is_some() {
            self.leave_focus(w, cx);
        } else {
            self.writing.focus = Some(
                self.tabs
                    .docs
                    .iter()
                    .map(|d| SavedPosition {
                        id: d.stamp.id,
                        editor: d.view.input.read(cx).scroll_offset(),
                        preview: d.view.scroll.logical_scroll_top(),
                    })
                    .collect(),
            );
            self.writing.search = None;
            self.document_focus(cx).focus(w, cx);
            cx.notify();
        }
    }
    pub(super) fn leave_focus(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(positions) = self.writing.focus.take() {
            for p in positions {
                if let Some(doc) = self.tabs.get(p.id) {
                    doc.view
                        .input
                        .update(cx, |s, cx| s.set_scroll_offset(p.editor, cx));
                    doc.view.scroll.scroll_to(p.preview);
                }
            }
            self.document_focus(cx).focus(w, cx);
            cx.notify();
        }
    }
    pub(super) fn writing_button(
        &self,
        id: &'static str,
        label: &'static str,
        action: fn(&mut Self, &mut Window, &mut Context<Self>),
        cx: &Context<Self>,
    ) -> AnyElement {
        let hover = cx.theme().muted;
        h_flex()
            .id(id)
            .w(px(27.))
            .h(px(27.))
            .flex_shrink_0()
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .hover(move |b| b.bg(hover))
            .child(label)
            .tooltip(move |w, cx| Tooltip::new(id).build(w, cx))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |d, _, w, cx| action(d, w, cx)))
            .into_any_element()
    }
    pub(super) fn format_bar(&self, w: &Window, cx: &Context<Self>) -> Option<AnyElement> {
        let state = self.tabs.current().view.input.read(cx);
        if self.palette.is_some()
            || self.writing.search.is_some()
            || self.tabs.current().view.composing
            || !state.focus_handle(cx).is_focused(w)
        {
            return None;
        }
        let range = state.selected_range();
        if range.is_empty() {
            return None;
        }
        let bounds = state
            .range_to_bounds(&range)
            .or_else(|| state.range_to_bounds(&(range.end..range.end)))
            .or_else(|| state.range_to_bounds(&(range.start..range.start)))?;
        let area = self.writing.editor_bounds?;
        if bounds.bottom() < area.top() || bounds.top() > area.bottom() {
            return None;
        }
        let x = (bounds.left() - area.left())
            .max(px(8.))
            .min(area.size.width - px(126.));
        let y = if bounds.top() - area.top() > px(42.) {
            bounds.top() - area.top() - px(38.)
        } else {
            bounds.bottom() - area.top() + px(4.)
        };
        let t = cx.theme();
        Some(
            h_flex()
                .on_prepaint({
                    let desk = cx.entity();
                    move |bounds, _, cx| {
                        desk.update(cx, |d, _| d.writing.format_bounds = Some(bounds))
                    }
                })
                .absolute()
                .left(x)
                .top(y.min(area.size.height - px(38.)))
                .gap_1()
                .p_1()
                .bg(t.background)
                .border_1()
                .border_color(t.border)
                .rounded_md()
                .shadow_md()
                .occlude()
                .child(self.writing_button("Bold", "B", |d, w, cx| d.run(Op::Bold, w, cx), cx))
                .child(self.writing_button("Italic", "I", |d, w, cx| d.run(Op::Italic, w, cx), cx))
                .child(self.writing_button(
                    "Inline Code",
                    "<>",
                    |d, w, cx| d.run(Op::Code, w, cx),
                    cx,
                ))
                .into_any_element(),
        )
    }
}
