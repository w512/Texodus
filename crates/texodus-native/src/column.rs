use super::*;

/// Space around the text. The first lines of both panes are level.
pub(super) const TOP: Pixels = px(12.);
pub(super) const EDITOR_RIGHT: Pixels = px(20.);
pub(super) const PREVIEW_SIDE: Pixels = px(27.);

/// Sizes of the previous frame that limit the text width in Split.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct Panes {
    editor: Pixels,
    preview: Pixels,
    /// Line numbers and the margins of the editor column.
    inset: Pixels,
    /// Line numbers of the preview, without its usual margin.
    pub(super) gutter: Pixels,
}
impl Panes {
    /// How much the editor column is wider than a preview column with the same text width.
    pub(super) fn editor_extra(&self) -> Pixels {
        if self.inset == px(0.) {
            return px(0.);
        }
        self.inset - PREVIEW_SIDE * 2.
    }
    /// The widest preview column that both panes can hold.
    pub(super) fn common_width(&self, width: Option<Pixels>) -> Option<Pixels> {
        if self.editor == px(0.) || self.preview == px(0.) {
            return width;
        }
        let limit = (self.editor - self.editor_extra())
            .min(self.preview - self.gutter)
            .floor()
            .max(px(80.));
        Some(width.map_or(limit, |width| width.min(limit)))
    }
}

#[derive(Clone, Copy)]
enum Edge {
    Column { preview: bool, right: bool },
    Sidebar,
    Sections,
}

#[derive(Clone, Copy)]
pub(super) struct Drag {
    edge: Edge,
    start: Pixels,
    initial: Pixels,
    available: Pixels,
    value: Option<u16>,
}

impl Drag {
    pub(super) fn column_width(self) -> Option<u16> {
        self.value
            .filter(|_| matches!(self.edge, Edge::Column { .. }))
    }

    fn sidebar(self) -> bool {
        matches!(self.edge, Edge::Sidebar)
    }

    fn coordinate(self, position: Point<Pixels>) -> Pixels {
        if matches!(self.edge, Edge::Sections) {
            position.y
        } else {
            position.x
        }
    }

    fn moved(&self, position: Pixels) -> Option<u16> {
        let delta = f32::from(position - self.start);
        if self.value.is_none() && delta.abs() < 2. {
            return None;
        }
        if matches!(self.edge, Edge::Sections) {
            let height = f32::from(self.available);
            let top = (f32::from(self.initial) + delta).clamp(SECTION_MIN, height - SECTION_MIN);
            return Some((1000. * top / height).round() as u16);
        }
        let Edge::Column { right, .. } = self.edge else {
            let width = (f32::from(self.initial) + delta).round();
            return Some(width.clamp(Settings::SIDEBAR_MIN as f32, self.available.into()) as u16);
        };
        let width = f32::from(self.initial) + if right { 2. * delta } else { -2. * delta };
        let max = f32::from(self.available).floor().clamp(360., 1600.);
        Some(width.round().clamp(360., max) as u16)
    }
}

pub(super) const SECTION_MIN: f32 = 68.;
const DIVIDER_HEIGHT: f32 = 10.;

impl Desk {
    pub(super) fn workspace_share(&self) -> u16 {
        self.writing
            .resize
            .filter(|d| matches!(d.edge, Edge::Sections))
            .and_then(|d| d.value)
            .unwrap_or(self.prefs.workspace_share)
    }

    pub(super) fn section_handle(&self, color: Hsla, cx: &Context<Self>) -> Stateful<Div> {
        let accent = cx.theme().drag_border;
        let active = self
            .writing
            .resize
            .is_some_and(|d| matches!(d.edge, Edge::Sections));
        div()
            .id("section-divider")
            .group("section-divider")
            .h(px(DIVIDER_HEIGHT))
            .flex_shrink_0()
            .flex()
            .items_center()
            .cursor_row_resize()
            .occlude()
            .child(
                div()
                    .h(px(1.))
                    .flex_1()
                    .mx_2()
                    .bg(if active { accent } else { color })
                    .group_hover("section-divider", move |line| line.bg(accent)),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|d, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let Some(bounds) = d.sidebar.section_bounds else {
                        return;
                    };
                    let height = f32::from(bounds.size.height) - DIVIDER_HEIGHT;
                    if event.click_count == 2 {
                        d.writing.resize = None;
                        d.prefs.workspace_share = Settings::default().workspace_share;
                        d.persist(cx);
                    } else if height > SECTION_MIN * 2. {
                        let top = height * d.workspace_share() as f32 / 1000.;
                        d.writing.resize = Some(Drag {
                            edge: Edge::Sections,
                            start: event.position.y,
                            initial: px(top.clamp(SECTION_MIN, height - SECTION_MIN)),
                            available: px(height),
                            value: None,
                        });
                    }
                    cx.notify();
                }),
            )
    }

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
        let active = self
            .writing
            .resize
            .filter(|d| matches!(d.edge, Edge::Column { preview: p, .. } if p == preview));
        let owner = cx.entity();
        let accent = cx.theme().drag_border;
        let input = self.tabs.current().view.input.downgrade();
        let extra = if preview {
            self.writing.panes.gutter
        } else {
            self.writing.panes.editor_extra()
        };
        let edges = canvas(
            move |bounds, window, _| {
                // The width without line numbers. The margins stay the same.
                let available = (bounds.size.width - extra).max(px(1.));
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
                            edge: Edge::Column { preview, right },
                            start: px(0.),
                            initial,
                            available,
                            value: None,
                        },
                    )
                })
            },
            move |bounds, edges, window, cx| {
                // The content is painted already, so its layout is of this frame.
                let inset = input
                    .upgrade()
                    .and_then(|input| input.read(cx).text_inset())
                    .map(|inset| inset + EDITOR_RIGHT);
                let owner = owner.clone();
                let mut panes = owner.read(cx).writing.panes;
                if preview {
                    panes.preview = bounds.size.width;
                } else {
                    panes.editor = bounds.size.width;
                    panes.inset = inset.unwrap_or(panes.inset);
                }
                if panes != owner.read(cx).writing.panes {
                    let owner = owner.clone();
                    window.defer(cx, move |_, cx| {
                        owner.update(cx, |desk, cx| {
                            let current = &mut desk.writing.panes;
                            if preview {
                                current.preview = panes.preview;
                            } else {
                                current.editor = panes.editor;
                                current.inset = panes.inset;
                            }
                            cx.notify();
                        });
                    });
                }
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
            .when_some(active.and_then(|d| d.value), |panel, width| {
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

    fn sidebar_limit(&self, w: &Window) -> Pixels {
        // Leave room for both split panes or a strip to dismiss the overlay.
        let reserve = if sidebar::narrow(w) {
            40.
        } else if self.effective_layout() == Layout::Split {
            440.
        } else {
            360.
        };
        (w.viewport_size().width - px(reserve)).floor().clamp(
            px(Settings::SIDEBAR_MIN as f32),
            px(Settings::SIDEBAR_MAX as f32),
        )
    }

    pub(super) fn sidebar_width(&self, w: &Window) -> Pixels {
        let width = self
            .writing
            .resize
            .filter(|d| d.sidebar())
            .and_then(|d| d.value)
            .unwrap_or(self.prefs.sidebar_width);
        px(width as f32).min(self.sidebar_limit(w))
    }

    pub(super) fn sidebar_handle(&self, w: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let width = self.sidebar_width(w);
        let accent = cx.theme().drag_border;
        div()
            .id("sidebar-resize")
            .absolute()
            .top_0()
            .left(width - px(8.))
            // Include the boundary pixel, where the column handle also starts.
            .w(px(9.))
            .h_full()
            .occlude()
            .cursor_col_resize()
            .border_r_1()
            .border_color(rgba(0x00000000))
            .hover(move |b| b.border_color(accent))
            .when(self.writing.resize.is_some_and(Drag::sidebar), |b| {
                b.border_color(accent)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |d, event: &MouseDownEvent, w, cx| {
                    cx.stop_propagation();
                    if event.click_count == 2 {
                        d.writing.resize = None;
                        d.prefs.sidebar_width = Settings::default().sidebar_width;
                        d.persist(cx);
                    } else {
                        d.writing.resize = Some(Drag {
                            edge: Edge::Sidebar,
                            start: event.position.x,
                            initial: width,
                            available: d.sidebar_limit(w),
                            value: None,
                        });
                    }
                    cx.notify();
                }),
            )
    }

    // Window listeners keep the drag alive across the split or outside the
    // column. Register before the first press so fast drags need no extra frame.
    pub(super) fn resize_events(&self, cx: &Context<Self>) -> AnyElement {
        let owner = cx.entity();
        let cursor = self.writing.resize.map(|drag| match drag.edge {
            Edge::Sections => CursorStyle::ResizeUpDown,
            _ => CursorStyle::ResizeLeftRight,
        });
        canvas(
            move |bounds, w, _| {
                cursor.map(|style| (style, w.insert_hitbox(bounds, HitboxBehavior::Normal)))
            },
            move |_, hit, w, _| {
                if let Some((style, hit)) = hit {
                    w.set_cursor_style(style, &hit);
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
                    let next = drag.moved(drag.coordinate(e.position));
                    if next != drag.value {
                        mover.update(cx, |d, cx| {
                            d.writing.resize = Some(Drag {
                                value: next,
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
                        let Some(drag) = d.writing.resize.take() else {
                            return;
                        };
                        if let Some(value) = drag.moved(drag.coordinate(e.position)) {
                            match drag.edge {
                                Edge::Column { .. } => d.set_column_width(value, w, cx),
                                Edge::Sidebar => {
                                    d.prefs.sidebar_width = value;
                                    d.persist(cx);
                                }
                                Edge::Sections => {
                                    d.prefs.workspace_share = value;
                                    d.persist(cx);
                                }
                            }
                        }
                        cx.notify();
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
    use super::{Drag, Edge, PREVIEW_SIDE, Panes, px};

    #[test]
    fn split_text_has_the_same_width_in_both_panes() {
        let text = |panes: &Panes, width| {
            let column = panes.common_width(width).unwrap();
            let editor = column + panes.editor_extra();
            assert!(editor <= panes.editor && column <= panes.preview);
            assert_eq!(editor - panes.inset, column - PREVIEW_SIDE * 2.);
            column - PREVIEW_SIDE * 2.
        };
        let panes = Panes {
            editor: px(590.),
            preview: px(590.),
            inset: px(100.),
            gutter: px(0.),
        };
        assert_eq!(text(&panes, None), px(490.));
        assert_eq!(text(&panes, Some(px(454.))), px(400.));
        let narrow = Panes {
            preview: px(300.),
            ..panes
        };
        assert_eq!(text(&narrow, Some(px(720.))), px(246.));
        let numbered = Panes {
            gutter: px(60.),
            ..panes
        };
        let column = numbered.common_width(None).unwrap();
        assert_eq!(column, px(530.));
        assert_eq!(Panes::default().common_width(None), None);
    }

    #[test]
    fn divider_tracks_vertical_motion_and_leaves_both_headers_visible() {
        let drag = Drag {
            edge: Edge::Sections,
            start: px(300.),
            initial: px(250.),
            available: px(500.),
            value: None,
        };
        let position = gpui::point(px(10.), px(350.));
        assert_eq!(drag.moved(drag.coordinate(position)), Some(600));
        assert_eq!(drag.moved(px(0.)), Some(136));
        assert_eq!(drag.moved(px(900.)), Some(864));
    }

    #[test]
    fn sidebar_tracks_pointer_and_respects_available_space() {
        let drag = Drag {
            edge: Edge::Sidebar,
            start: px(200.),
            initial: px(203.),
            available: px(520.),
            value: None,
        };
        assert_eq!(drag.moved(px(201.)), None);
        assert_eq!(drag.moved(px(260.)), Some(263));
        assert_eq!(drag.moved(px(50.)), Some(160));
        assert_eq!(drag.moved(px(800.)), Some(520));
    }

    #[test]
    fn drag_is_symmetric_and_bounded() {
        let left = Drag {
            edge: Edge::Column {
                preview: false,
                right: false,
            },
            start: px(100.),
            initial: px(720.),
            available: px(1100.),
            value: None,
        };
        let right = Drag {
            edge: Edge::Column {
                preview: false,
                right: true,
            },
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
