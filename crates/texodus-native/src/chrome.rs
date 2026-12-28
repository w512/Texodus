use super::*;
use gpui_component::{
    Colorize as _, Icon, IconName, TitleBar,
    button::{Button, ButtonVariants},
    menu::{ContextMenuExt, DropdownMenu},
    tooltip::Tooltip,
};
use std::borrow::Cow;

pub(super) struct Assets;
impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let svg = match path {
            "texodus/pin.svg" => {
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round"><path d="M8 3h8l-1 8 3 3v1H6v-1l3-3z M12 15v6"/></svg>"#
            }
            "texodus/editor.svg" => {
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linejoin="round"><path d="M4 15 16 3q1-1 2 0l3 3q1 1 0 2L9 20l-6 1z M14 5l5 5"/></svg>"#
            }
            "texodus/split.svg" => {
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75"><rect x="2" y="4" width="20" height="16" rx="2"/><path d="M12 4v16"/></svg>"#
            }
            _ => return gpui_component_assets::Assets.load(path),
        };
        Ok(Some(Cow::Borrowed(svg.as_bytes())))
    }
    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        gpui_component_assets::Assets.list(path)
    }
}

#[derive(Clone)]
struct TabDrag {
    id: Id,
    title: String,
    pinned: bool,
}
impl Render for TabDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_2()
            .max_w(px(180.))
            .truncate()
            .rounded_md()
            .shadow_md()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .text_sm()
            .child(self.title.clone())
    }
}
#[derive(Clone, Copy)]
struct Colors {
    bar: Hsla,
    active: Hsla,
    muted: Hsla,
    accent: Hsla,
    line: Hsla,
    hover: Hsla,
}
impl Colors {
    fn new(cx: &App, scheme: texodus_core::settings::Scheme) -> Self {
        if scheme != texodus_core::settings::Scheme::Native {
            let t = cx.theme();
            return Self {
                bar: t.title_bar,
                active: t.background,
                muted: t.foreground.mix_oklab(t.background, 0.78),
                accent: t.primary.mix_oklab(t.foreground, 0.78),
                line: t.border,
                hover: t.background.mix_oklab(t.foreground, 0.89),
            };
        }
        let color = |light, dark| Hsla::from(rgb(if cx.theme().is_dark() { dark } else { light }));
        Self {
            bar: color(0xf2f4f7, 0x282a30),
            active: color(0xffffff, 0x3d424b),
            muted: color(0x5d6879, 0xadb3bf),
            accent: color(0x0869cf, 0x60adff),
            line: color(0xdfe3e9, 0x373b44),
            hover: color(0xe3e8ee, 0x343840),
        }
    }
}

impl Desk {
    fn control(
        &self,
        label: &'static str,
        op: Op,
        icon: Icon,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = Colors::new(cx, self.prefs.scheme);
        h_flex()
            .id(label)
            .w(px(35.))
            .h(px(26.))
            .rounded(px(5.))
            .justify_center()
            .flex_shrink_0()
            .cursor_pointer()
            .text_color(c.muted)
            .when(active, |b| b.bg(c.active).text_color(c.accent).shadow_sm())
            .when(!active, |b| {
                b.hover(move |b| b.bg(c.hover).text_color(c.accent))
            })
            .child(icon.size(px(18.)))
            .tooltip(move |w, cx| Tooltip::new(label).build(w, cx))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |desk, _, w, cx| desk.run(op, w, cx)))
            .into_any_element()
    }
    pub(super) fn header(&self, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        use Op::*;
        let c = Colors::new(cx, self.prefs.scheme);
        if self.writing.focus.is_some() {
            return TitleBar::new()
                .h(px(53.))
                .pl(px(80.))
                .bg(c.bar)
                .child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .pr_3()
                        .child(
                            div()
                                .flex_1()
                                .text_color(c.muted)
                                .child(self.tabs.current().title()),
                        )
                        .child(self.button("Exit Focus", Focus, true, cx)),
                )
                .into_any_element();
        }
        let fg = cx.theme().foreground;
        let mut tabs = h_flex()
            .id("tabs")
            .flex_1()
            .min_w_0()
            .h_full()
            .gap_1()
            .track_scroll(&self.tab_scroll)
            .overflow_x_scroll();
        for d in &self.tabs.docs {
            let id = d.stamp.id;
            let selected = id == self.tabs.active;
            let warning = d.external.is_some() || d.save_error.is_some();
            let title = d.title();
            let pinned = d.pinned;
            let focus = self.focus.clone();
            let tip = d
                .disk
                .as_ref()
                .map(|f| f.path.display().to_string())
                .unwrap_or_else(|| title.clone());
            tabs = tabs.child(
                h_flex()
                    .id(("tab", id as usize))
                    .flex_shrink_0()
                    .h(px(32.))
                    .w(if sidebar::narrow(w) {
                        px(139.)
                    } else {
                        px(177.)
                    })
                    .rounded(px(8.))
                    .gap(px(7.))
                    .px_2()
                    .cursor_pointer()
                    .text_size(px(13.))
                    .text_color(c.muted)
                    .when(selected, |b| {
                        b.bg(c.active)
                            .text_color(fg)
                            .font_weight(FontWeight::SEMIBOLD)
                            .shadow_sm()
                    })
                    .when(!selected, |b| b.hover(move |b| b.bg(c.hover)))
                    .child(div().flex_1())
                    .child(
                        (if warning {
                            Icon::new(IconName::TriangleAlert)
                        } else if pinned {
                            Icon::default().path("texodus/pin.svg")
                        } else {
                            Icon::new(IconName::File)
                        })
                        .size(px(15.))
                        .text_color(if warning {
                            rgb(0xd38a29).into()
                        } else if selected {
                            c.accent
                        } else {
                            c.muted
                        }),
                    )
                    .on_drag(
                        TabDrag {
                            id,
                            title: title.clone(),
                            pinned,
                        },
                        |data, _, _, cx| cx.new(|_| data.clone()),
                    )
                    .drag_over::<TabDrag>(move |s, data, _, _| {
                        if data.pinned == pinned {
                            s.bg(c.hover).border_b_2().border_color(c.accent)
                        } else {
                            s
                        }
                    })
                    .on_drop(cx.listener(move |desk, data: &TabDrag, w, cx| {
                        if data.pinned == pinned {
                            desk.tabs.move_tab(data.id, id);
                            desk.activate(data.id, w, cx);
                        }
                    }))
                    .child(div().min_w_0().truncate().child(title))
                    .child(div().flex_1())
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |d, _, w, cx| d.activate(id, w, cx)))
                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                    .child(
                        h_flex()
                            .id(("close", id as usize))
                            .justify_center()
                            .size(px(17.))
                            .flex_shrink_0()
                            .rounded_sm()
                            .text_color(c.muted)
                            .hover(move |b| b.bg(c.hover).text_color(fg))
                            .when(d.dirty(), |b| {
                                b.child(div().rounded_full().bg(c.accent).size(px(7.)))
                            })
                            .when(!d.dirty(), |b| {
                                b.child(Icon::new(IconName::Close).size(px(13.)))
                            })
                            .tooltip(|w, cx| Tooltip::new("Close tab").build(w, cx))
                            .on_click(cx.listener(move |d, _, w, cx| {
                                cx.stop_propagation();
                                d.activate(id, w, cx);
                                d.close(false, w, cx)
                            })),
                    )
                    .context_menu(move |menu, _, _| {
                        menu.action_context(focus.clone())
                            .menu(
                                if pinned { "Unpin Tab" } else { "Pin Tab" },
                                Box::new(Command(PinId(id))),
                            )
                            .menu("Reopen Closed Tab", Box::new(Command(Reopen)))
                    }),
            )
        }
        let pinned = self.tabs.current().pinned;
        let prefs = self.prefs;
        let focus = self.document_focus(cx);
        let action = |op| Box::new(Command(op));
        let sidebar_visible = self.sidebar_visible(w);
        let more = Button::new("more")
            .ghost()
            .icon(IconName::Ellipsis)
            .tooltip("More actions")
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, w, cx| {
                menu.action_context(focus.clone())
                    .scrollable(true)
                    .max_h(w.viewport_size().height - px(66.))
                    .menu("Command Palette…", action(Palette))
                    .menu("Toggle Focus Mode", action(Focus))
                    .menu("Settings…", action(Preferences))
                    .menu("New", action(New))
                    .menu("New Window", action(NewWindow))
                    .menu("Quick Open…", action(QuickOpen))
                    .menu_with_check("Pin Tab", pinned, action(Pin))
                    .menu("Reopen Closed Tab", action(Reopen))
                    .menu("Open…", action(Open))
                    .menu("Open Folder…", action(OpenFolder))
                    .separator()
                    .menu("Save", action(Save))
                    .menu("Save As…", action(SaveAs))
                    .submenu("Export", w, cx, move |m, _, _| {
                        m.menu("HTML…", action(Export(exporting::Format::Html)))
                            .menu("PDF…", action(Export(exporting::Format::Pdf)))
                            .menu("TXT…", action(Export(exporting::Format::Txt)))
                    })
                    .menu_with_check("Auto Save", prefs.auto_save, action(AutoSave))
                    .menu_with_check(
                        "Restore Tabs on Launch",
                        prefs.restore_session,
                        action(Restore),
                    )
                    .separator()
                    .menu("Find", action(Find))
                    .menu("Find and Replace…", action(Replace))
                    .submenu("Format", w, cx, move |m, _, _| {
                        let mut m = m.scrollable(true).max_h(px(385.));
                        for (name, format) in menu::formats() {
                            m = m.menu(name, action(menu::format_op(format)));
                        }
                        m
                    })
                    .submenu("Sidebar", w, cx, move |m, _, _| {
                        m.menu_with_check("Show Sidebar", sidebar_visible, action(Sidebar))
                            .menu_with_check(
                                "Show Workspace",
                                prefs.show_workspace,
                                action(Workspace),
                            )
                            .menu_with_check("Show Outline", prefs.show_outline, action(Outline))
                    })
                    .submenu("Appearance", w, cx, move |m, _, _| {
                        m.menu("Larger Text", action(Larger))
                            .menu("Smaller Text", action(Smaller))
                            .separator()
                            .menu_with_check(
                                "System",
                                prefs.theme == Appearance::System,
                                action(System),
                            )
                            .menu_with_check(
                                "Light",
                                prefs.theme == Appearance::Light,
                                action(Light),
                            )
                            .menu_with_check("Dark", prefs.theme == Appearance::Dark, action(Dark))
                    })
                    .menu_with_check("Sync Scrolling", prefs.sync, action(Sync))
                    .separator()
                    .menu("About Texodus", action(About))
            });
        let modes = h_flex()
            .flex_shrink_0()
            .bg(c.hover)
            .p(px(3.))
            .rounded(px(8.))
            .gap(px(2.))
            .child(self.control(
                "Editor",
                Editor,
                Icon::default().path("texodus/editor.svg"),
                prefs.layout == Layout::Editor,
                cx,
            ))
            .child(self.control(
                "Split",
                Split,
                Icon::default().path("texodus/split.svg"),
                prefs.layout == Layout::Split,
                cx,
            ))
            .child(self.control(
                "Preview",
                Preview,
                Icon::new(IconName::Eye),
                prefs.layout == Layout::Preview,
                cx,
            ));
        let bar = h_flex()
            .w_full()
            .h_full()
            .min_w_0()
            .pr_3()
            .gap_2()
            .child(self.control(
                "Toggle Sidebar",
                Sidebar,
                Icon::new(IconName::PanelLeft),
                self.sidebar_visible(w),
                cx,
            ))
            .child(tabs)
            .child(self.control("New tab", New, Icon::new(IconName::Plus), false, cx))
            .child(modes)
            .child(more);
        if cfg!(target_os = "macos") {
            TitleBar::new()
                .h(px(53.))
                .pl(if w.is_fullscreen() { px(0.) } else { px(80.) })
                .bg(c.bar)
                .border_color(c.line)
                .child(bar)
                .into_any_element()
        } else {
            div()
                .h(px(53.))
                .w_full()
                .pl_2()
                .flex_shrink_0()
                .bg(c.bar)
                .border_b_1()
                .border_color(c.line)
                .child(bar)
                .into_any_element()
        }
    }

    pub(super) fn status_bar(&self, cx: &App) -> AnyElement {
        let doc = self.tabs.current();
        let c = Colors::new(cx, self.prefs.scheme);
        let (label, icon, color) = if doc.external.is_some() || doc.save_error.is_some() {
            (
                if doc.external.is_some() {
                    "External change"
                } else {
                    "Save failed"
                },
                IconName::TriangleAlert,
                Hsla::from(rgb(0xd38a29)),
            )
        } else if self.busy {
            ("Working…", IconName::Ellipsis, c.muted)
        } else if doc.dirty() {
            ("Modified", IconName::File, c.accent)
        } else if doc.disk.is_some() {
            (
                "Saved",
                IconName::Check,
                Hsla::from(rgb(if cx.theme().is_dark() {
                    0x73ccb4
                } else {
                    0x14745f
                })),
            )
        } else {
            ("New", IconName::File, c.muted)
        };
        let format = doc.disk.as_ref().map(|d| d.format).unwrap_or_default();
        let words = doc
            .view
            .index
            .as_ref()
            .map(|(_, i)| match i.words {
                1 => "1 word".to_string(),
                n => format!("{n} words"),
            })
            .unwrap_or_else(|| "…".into());
        h_flex()
            .w_full()
            .flex_shrink_0()
            .h(px(25.))
            .px(px(17.))
            .gap(px(18.))
            .text_size(px(11.5))
            .bg(
                if self.prefs.scheme == texodus_core::settings::Scheme::Native {
                    rgb(if cx.theme().is_dark() {
                        0x1b2030
                    } else {
                        0xe9edf4
                    })
                    .into()
                } else {
                    c.bar
                },
            )
            .text_color(c.muted)
            .border_t_1()
            .border_color(c.line)
            .child(
                h_flex()
                    .gap(px(6.))
                    .child(Icon::new(icon).size(px(15.)).text_color(color))
                    .child(label),
            )
            .child(div().flex_1())
            .child(words)
            .child(if format.bom { "UTF-8 BOM" } else { "UTF-8" })
            .child(if format.crlf { "CRLF" } else { "LF" })
            .child(doc.view.status())
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui::{
        Context, Entity, Focusable as _, InteractiveElement as _, IntoElement, Modifiers,
        MouseButton, ParentElement as _, Render, Styled as _, TestAppContext, Window, actions,
        deferred, div, point, px, size,
    };
    use gpui_component::menu::PopupMenu;

    actions!(submenu_test, [Chosen]);

    struct Host {
        menu: Entity<PopupMenu>,
        chosen: usize,
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .on_action(cx.listener(|host, _: &Chosen, _, _| host.chosen += 1))
                .child(
                    deferred(
                        div()
                            .absolute()
                            .left(px(500.))
                            .top(px(10.))
                            .child(self.menu.clone()),
                    )
                    .with_priority(1),
                )
        }
    }

    /// The More menu scrolls, and scrolling used to clip its submenus away.
    #[gpui::test]
    fn submenu_of_a_scrollable_menu_opens_beside_it(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (host, cx) = cx.add_window_view(|w, cx| {
            let menu = PopupMenu::build(w, cx, |menu, w, cx| {
                menu.scrollable(true)
                    .max_h(px(200.))
                    .min_w(px(200.))
                    .submenu("Export", w, cx, |menu, _, _| {
                        menu.min_w(px(200.)).menu("HTML", Box::new(Chosen))
                    })
                    .menu("Save", Box::new(gpui_component::input::Undo))
            });
            menu.focus_handle(cx).focus(w, cx);
            Host { menu, chosen: 0 }
        });
        cx.simulate_resize(size(px(800.), px(600.)));
        cx.run_until_parked();

        cx.simulate_mouse_move(point(px(560.), px(28.)), None, Modifiers::default());
        cx.run_until_parked();
        // Left of the menu, where only the submenu can be.
        let html = point(px(440.), px(28.));
        cx.simulate_mouse_move(html, None, Modifiers::default());
        cx.simulate_mouse_down(html, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(html, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        assert_eq!(host.read_with(cx, |host, _| host.chosen), 1);
    }
}
