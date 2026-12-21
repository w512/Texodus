use super::*;

#[derive(Clone, Copy)]
pub(super) struct Drag {
    preview: bool,
    right: bool,
    start: Pixels,
    initial: Pixels,
    available: Pixels,
    pub width: Option<u16>,
}

impl Drag {
    fn moved(&self, x: Pixels) -> Option<u16> {
        let delta = f32::from(x - self.start);
        if self.width.is_none() && delta.abs() < 2. {
            return None;
        }
        let width = f32::from(self.initial) + if self.right { 2. * delta } else { -2. * delta };
        let max = f32::from(self.available).floor().clamp(360., 1600.);
        Some(width.round().clamp(360., max) as u16)
    }
}

impl Desk {
    fn set_column_width(&mut self, width: u16, w: &mut Window, cx: &mut Context<Self>) {
        let previous = self.prefs;
        self.prefs.document_width = width;
        self.changed(previous, w, cx);
        cx.notify();
    }

    pub(super) fn column_panel(
        &self,
        content: AnyElement,
        preview: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let width = self.column_width();
        let split = self.effective_layout() == Layout::Split;
        let active = self.writing.resize.filter(|d| d.preview == preview);
        let owner = cx.entity();
        let accent = cx.theme().drag_border;
        let edges = canvas(
            move |bounds, window, _| {
                let available = bounds.size.width;
                let initial = width.unwrap_or(available).min(available);
                let margin = (available - initial) * 0.5;
                [false, true].map(|right| {
                    // Keep the splitter and the editor scrollbar independently accessible.
                    let reserve = if right && !preview {
                        12.
                    } else if split && !right && preview {
                        6.
                    } else {
                        0.
                    };
                    let inset = if right && !preview && margin >= px(18.) {
                        // Only the outer edge touches the scrollbar track.
                        margin - px(11.)
                    } else {
                        (margin - px(6.)).max(px(reserve))
                    };
                    let x = if right {
                        bounds.right() - inset - px(12.)
                    } else {
                        bounds.left() + inset
                    };
                    let rect =
                        Bounds::new(point(x, bounds.top()), size(px(12.), bounds.size.height));
                    let hit = window.insert_hitbox(rect, HitboxBehavior::BlockMouseExceptScroll);
                    let guide = if right {
                        bounds.right() - margin - px(1.)
                    } else {
                        bounds.left() + margin
                    };
                    (
                        hit,
                        guide,
                        Drag {
                            preview,
                            right,
                            start: px(0.),
                            initial,
                            available,
                            width: None,
                        },
                    )
                })
            },
            move |bounds, edges, window, _| {
                for (hit, guide, mut drag) in edges {
                    let hovered = hit.is_hovered(window);
                    window.set_cursor_style(CursorStyle::ResizeLeftRight, &hit);
                    if hovered || active.is_some() {
                        window.paint_quad(fill(
                            Bounds::new(
                                point(guide, bounds.top()),
                                size(px(1.), bounds.size.height),
                            ),
                            accent,
                        ));
                    }
                    let id = hit.id;
                    window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, _| {
                        if phase.bubble() && id.is_hovered(window) != hovered {
                            window.refresh();
                        }
                    });
                    let owner = owner.clone();
                    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                        if !phase.bubble()
                            || event.button != MouseButton::Left
                            || !id.is_hovered(window)
                        {
                            return;
                        }
                        cx.stop_propagation();
                        owner.update(cx, |desk, cx| {
                            if event.click_count == 2 {
                                desk.writing.resize = None;
                                desk.set_column_width(0, window, cx);
                            } else if drag.available > px(360.) {
                                drag.start = event.position.x;
                                desk.writing.resize = Some(drag);
                                cx.notify();
                            }
                        })
                    });
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let t = cx.theme();
        div()
            .relative()
            .size_full()
            .child(content)
            .child(edges)
            .when_some(active.and_then(|d| d.width), |panel, width| {
                panel.child(
                    div()
                        .absolute()
                        .top(px(12.))
                        .left_0()
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .rounded_md()
                                .shadow_sm()
                                .bg(t.foreground)
                                .text_color(t.background)
                                .px_3()
                                .py_1()
                                .text_sm()
                                .child(format!("{width} px")),
                        ),
                )
            })
            .into_any_element()
    }

    // Window listeners keep the drag alive across the split or outside the
    // column. Register before the first press so fast drags need no extra frame.
    pub(super) fn column_events(&self, cx: &Context<Self>) -> AnyElement {
        let owner = cx.entity();
        let resizing = self.writing.resize.is_some();
        canvas(
            move |bounds, w, _| resizing.then(|| w.insert_hitbox(bounds, HitboxBehavior::Normal)),
            move |_, hit, w, _| {
                if let Some(hit) = hit {
                    w.set_cursor_style(CursorStyle::ResizeLeftRight, &hit);
                }
                let mover = owner.clone();
                w.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if !phase.capture() {
                        return;
                    }
                    let Some(drag) = mover.read(cx).writing.resize else {
                        return;
                    };
                    if e.pressed_button != Some(MouseButton::Left) {
                        return;
                    }
                    cx.stop_propagation();
                    let next = drag.moved(e.position.x);
                    if next != drag.width {
                        mover.update(cx, |d, cx| {
                            d.writing.resize = Some(Drag {
                                width: next,
                                ..drag
                            });
                            cx.notify();
                        });
                    }
                });
                w.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                    if !phase.capture()
                        || e.button != MouseButton::Left
                        || owner.read(cx).writing.resize.is_none()
                    {
                        return;
                    }
                    cx.stop_propagation();
                    owner.update(cx, |d, cx| {
                        if let Some(width) = d
                            .writing
                            .resize
                            .take()
                            .and_then(|drag| drag.moved(e.position.x))
                        {
                            d.set_column_width(width, w, cx);
                        } else {
                            cx.notify();
                        }
                    });
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Drag, px};

    #[test]
    fn drag_is_symmetric_and_bounded() {
        let left = Drag {
            preview: false,
            right: false,
            start: px(100.),
            initial: px(720.),
            available: px(1100.),
            width: None,
        };
        let right = Drag {
            right: true,
            ..left
        };
        assert_eq!(left.moved(px(101.)), None);
        assert_eq!(left.moved(px(155.)), Some(610));
        assert_eq!(right.moved(px(45.)), Some(610));
        assert_eq!(left.moved(px(700.)), Some(360));
        assert_eq!(right.moved(px(700.)), Some(1100));
        assert_eq!(
            Drag {
                available: px(2000.),
                ..right
            }
            .moved(px(700.)),
            Some(1600)
        );
    }
}
