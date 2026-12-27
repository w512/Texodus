use super::*;
use gpui_component::{
    Colorize as _, Icon, IconName,
    input::{Input, InputEvent},
};
use texodus_core::settings::{FolderName, Typeface};

struct Preferences {
    prefs: Settings,
    owner: WeakEntity<Desk>,
    parent: AnyWindowHandle,
    search: Entity<InputState>,
    image_folder: Entity<InputState>,
    section: Section,
    scroll: ScrollHandle,
}

impl Desk {
    pub(super) fn preferences(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(window) = self.settings_window
            && window.update(cx, |_, w, _| w.activate_window()).is_ok()
        {
            return;
        }
        let prefs = self.prefs;
        let owner = cx.weak_entity();
        let parent = w.window_handle();
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some("Texodus Settings".into()),
                ..Default::default()
            }),
            window_bounds: Some(WindowBounds::centered(size(px(792.), px(624.)), cx)),
            window_min_size: Some(size(px(720.), px(440.))),
            focus: !cfg!(feature = "smoke")
                || std::env::args_os().nth(1).is_none_or(|s| s != "--smoke"),
            ..Default::default()
        };
        // Open after the current update so the first frame can read the owner's settings.
        cx.defer(move |cx| {
            let result = cx.open_window(options, |w, cx| {
                let preferences = cx.new(|cx| {
                    let search = cx.new(|cx| InputState::new(w, cx).placeholder("Search settings"));
                    cx.subscribe(
                        &search,
                        |view: &mut Preferences, _, event: &InputEvent, cx| {
                            if matches!(event, InputEvent::Change) {
                                view.scroll.scroll_to_top_of_item(0);
                                cx.notify();
                            }
                        },
                    )
                    .detach();
                    search.focus_handle(cx).focus(w, cx);
                    let image_folder = cx.new(|cx| {
                        InputState::new(w, cx)
                            .placeholder(FolderName::default().as_str().to_owned())
                            .default_value(prefs.image_folder.as_str().to_owned())
                    });
                    cx.subscribe(
                        &image_folder,
                        |view: &mut Preferences, field, event: &InputEvent, cx| {
                            if matches!(event, InputEvent::Change) {
                                if let Some(name) = image_folder_name(&field.read(cx).value()) {
                                    view.change(|s| s.image_folder = name, cx);
                                }
                                cx.notify();
                            }
                        },
                    )
                    .detach();
                    // Reading Desk during render would associate its async work with this window.
                    if let Some(desk) = owner.upgrade() {
                        cx.observe(&desk, |view: &mut Preferences, d, cx| {
                            let next = d.read(cx).prefs;
                            if view.prefs != next {
                                view.prefs = next;
                                cx.notify();
                            }
                        })
                        .detach();
                    }
                    Preferences {
                        prefs,
                        owner: owner.clone(),
                        parent,
                        search,
                        image_folder,
                        section: Section::Appearance,
                        scroll: ScrollHandle::new(),
                    }
                });
                cx.new(|cx| Root::new(preferences, w, cx))
            });
            _ = owner.update(cx, |d, cx| match result {
                Ok(h) => d.settings_window = Some(h.into()),
                Err(e) => {
                    d.message = Some(format!("Unable to open settings · {e}"));
                    cx.notify();
                }
            });
        });
    }
}
/// An empty field stands for the default name.
fn image_folder_name(value: &str) -> Option<FolderName> {
    if value.trim().is_empty() {
        Some(FolderName::default())
    } else {
        FolderName::new(value)
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Appearance,
    Text,
    Files,
    Keys,
}

impl Preferences {
    fn change(&self, apply: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        _ = self.parent.update(cx, |_, w, cx| {
            _ = self.owner.update(cx, |d, cx| {
                let previous = d.prefs;
                apply(&mut d.prefs);
                d.changed(previous, w, cx);
            });
        });
        cx.notify();
    }
    fn choices<T: Copy + PartialEq + 'static>(
        label: &'static str,
        selected: T,
        options: &[(&'static str, T)],
        set: fn(&mut Settings, T),
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = cx.theme();
        let hover = t.background.mix_oklab(t.foreground, 0.9);
        let mut group = h_flex().p(px(3.)).gap(px(2.)).bg(t.muted).rounded_md();
        for &(name, val) in options {
            group = group.child(
                div()
                    .id((ElementId::from(label), name))
                    .px_2()
                    .py_1()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .when(val == selected, |b| {
                        b.bg(t.background)
                            .shadow_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(val != selected, |b| b.hover(move |b| b.bg(hover)))
                    .child(name)
                    .on_click(cx.listener(move |v, _, _, cx| v.change(|s| set(s, val), cx))),
            );
        }
        h_flex()
            .w_full()
            .justify_between()
            .flex_shrink_0()
            .child(label)
            .child(group)
            .into_any_element()
    }
    fn step(
        label: &'static str,
        val: String,
        adjust: fn(&mut Settings, i16),
        cx: &Context<Self>,
    ) -> AnyElement {
        let hover = cx.theme().muted;
        let button = |name: &'static str, delta| {
            h_flex()
                .id((ElementId::from(label), name))
                .w(px(32.))
                .h(px(30.))
                .rounded_md()
                .justify_center()
                .cursor_pointer()
                .hover(move |b| b.bg(hover))
                .child(name)
                .on_click(cx.listener(move |v, _, _, cx| v.change(|s| adjust(s, delta), cx)))
        };
        h_flex()
            .w_full()
            .justify_between()
            .flex_shrink_0()
            .child(label)
            .child(
                h_flex()
                    .rounded_md()
                    .border_1()
                    .border_color(cx.theme().border)
                    .child(button("−", -1))
                    .child(div().w(px(68.)).text_center().child(val))
                    .child(button("+", 1)),
            )
            .into_any_element()
    }
    fn content(&self, s: Settings, q: &str, cx: &Context<Self>) -> Div {
        let mut body = v_flex().w_full().gap_3().p_5();
        let mut count = 0;
        let matches = |section, label: &str| {
            if q.is_empty() {
                self.section == section
            } else {
                label.to_lowercase().contains(q)
            }
        };
        let title = |name: &'static str| {
            div()
                .pt_1()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(name)
        };
        let t = cx.theme();
        use Section::*;
        if matches(Appearance, "Appearance theme system light dark") {
            body = body.child(Self::choices(
                "Appearance",
                s.theme,
                &[
                    ("System", super::Appearance::System),
                    ("Light", super::Appearance::Light),
                    ("Dark", super::Appearance::Dark),
                ],
                |s, v| s.theme = v,
                cx,
            ));
            count += 1;
        }
        for (group, families) in [
            ("Default", std::slice::from_ref(&themes::NATIVE)),
            ("Texodus", themes::TEXODUS),
            ("GPUI Component", themes::COMPONENT),
        ] {
            let mut cards = h_flex().w_full().flex_wrap().gap_2().flex_shrink_0();
            let mut any = false;
            for family in families {
                if !matches(
                    Appearance,
                    &format!("Appearance themes colors {group} {}", family.label),
                ) {
                    continue;
                }
                any = true;
                let scheme = family.scheme;
                let [bg, primary, fg] = family.swatch(cx);
                let selected = s.scheme == scheme;
                let hover = t.primary;
                cards = cards.child(
                    h_flex()
                        .id((ElementId::from(group), family.label))
                        .w(px(167.))
                        .h(px(37.))
                        .px_2()
                        .gap_2()
                        .rounded_md()
                        .border_1()
                        .border_color(if selected { t.primary } else { t.border })
                        .cursor_pointer()
                        .when(selected, |b| {
                            b.bg(t.primary.mix_oklab(t.background, 0.11))
                                .font_weight(FontWeight::SEMIBOLD)
                        })
                        .hover(move |b| b.border_color(hover))
                        .child(
                            h_flex()
                                .w(px(40.))
                                .h(px(18.))
                                .rounded(px(4.))
                                .overflow_hidden()
                                .border_1()
                                .border_color(t.border)
                                .children([bg, primary, fg].map(|c| div().flex_1().h_full().bg(c))),
                        )
                        .child(div().text_size(px(12.5)).child(family.label))
                        .when(selected, |b| {
                            b.child(div().flex_1())
                                .child(Icon::new(IconName::Check).size(px(13.)))
                        })
                        .on_click(
                            cx.listener(move |v, _, _, cx| v.change(|s| s.scheme = scheme, cx)),
                        ),
                );
            }
            if any {
                count += 1;
                if group != "Default" {
                    body = body.child(title(group));
                }
                body = body.child(cards);
            }
        }
        let fonts = [
            ("System", Typeface::System),
            ("Mono", Typeface::Mono),
            ("Serif", Typeface::Serif),
            ("Courier", Typeface::Courier),
        ];
        let toggle = [("Off", false), ("On", true)];
        macro_rules! row {
            ($section:expr,$keywords:expr,$element:expr) => {
                if matches($section, $keywords) {
                    count += 1;
                    body = body.child($element);
                }
            };
        }
        row!(
            Text,
            "text smart typing brackets pairs lists indent",
            Self::choices(
                "Smart typing",
                s.smart_typing,
                &toggle,
                |s, v| s.smart_typing = v,
                cx
            )
        );
        row!(
            Text,
            "text editor font",
            Self::choices(
                "Editor font",
                s.editor_font,
                &fonts,
                |s, v| s.editor_font = v,
                cx
            )
        );
        row!(
            Text,
            "text editor font size",
            Self::step(
                "Editor Font Size",
                format!("{} px", s.size),
                Settings::adjust_editor_size,
                cx
            )
        );
        row!(
            Text,
            "text preview font",
            Self::choices(
                "Preview font",
                s.preview_font,
                &fonts,
                |s, v| s.preview_font = v,
                cx
            )
        );
        row!(
            Text,
            "text preview font size zoom scale",
            Self::step(
                "Preview Font Size",
                format!("{} px", s.preview_font_size()),
                Settings::adjust_preview_size,
                cx
            )
        );
        row!(
            Text,
            "text sync editor and preview font size",
            Self::choices(
                "Sync Editor and Preview Font Size",
                s.sync_font_size,
                &toggle,
                |s, v| s.sync_font_size = v,
                cx
            )
        );
        row!(
            Text,
            "text line height spacing",
            Self::step(
                "Line spacing",
                format!("{:.2}", f32::from(s.line_height) / 100.),
                |s, v| s.line_height = (i16::from(s.line_height) + v * 5).clamp(110, 220) as u8,
                cx
            )
        );
        row!(
            Text,
            "text document width column",
            v_flex()
                .gap_1()
                .child(Self::choices(
                    "Column width",
                    s.document_width,
                    &[
                        ("Auto", 0),
                        ("560 px", 560),
                        ("720 px", 720),
                        ("960 px", 960)
                    ],
                    |s, v| s.document_width = v,
                    cx
                ))
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(if matches!(s.document_width, 0 | 560 | 720 | 960) {
                            "Drag either column edge to resize. Double-click to reset.".to_owned()
                        } else {
                            format!(
                                "Custom width {} px · Double-click an edge to reset.",
                                s.document_width
                            )
                        })
                )
        );
        row!(
            Text,
            "text line numbers preview",
            Self::choices(
                "Line Numbers in Preview",
                s.preview_lines,
                &toggle,
                |s, v| s.preview_lines = v,
                cx
            )
        );
        row!(
            Text,
            "text layout editor split preview",
            Self::choices(
                "Layout",
                s.layout,
                &[
                    ("Editor", Layout::Editor),
                    ("Split", Layout::Split),
                    ("Preview", Layout::Preview)
                ],
                |s, v| s.layout = v,
                cx
            )
        );
        row!(
            Text,
            "text sync scroll",
            Self::choices("Sync scrolling", s.sync, &toggle, |s, v| s.sync = v, cx)
        );
        row!(
            Files,
            "files auto save",
            Self::choices(
                "Auto save",
                s.auto_save,
                &toggle,
                |s, v| s.auto_save = v,
                cx
            )
        );
        row!(
            Files,
            "files restore tabs session launch",
            Self::choices(
                "Restore tabs on launch",
                s.restore_session,
                &toggle,
                |s, v| s.restore_session = v,
                cx
            )
        );
        let valid = image_folder_name(&self.image_folder.read(cx).value()).is_some();
        row!(
            Files,
            "files image folder assets attachments paste drop",
            v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .flex_shrink_0()
                        .child("Image folder")
                        .child(div().w(px(220.)).child(Input::new(&self.image_folder)))
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(if valid {
                            t.muted_foreground
                        } else {
                            t.danger
                        })
                        .child(if valid {
                            "Pasted and dropped images are saved in this folder beside the document."
                        } else {
                            "Enter a single folder name without special characters."
                        })
                )
        );
        #[cfg(target_os = "macos")]
        if updater::ready() {
            let enabled = updater::automatic();
            row!(
                Files,
                "files automatic updates sparkle",
                h_flex()
                    .w_full()
                    .justify_between()
                    .flex_shrink_0()
                    .child("Automatically check for updates")
                    .child(
                        div()
                            .id("auto-updates")
                            .rounded_md()
                            .bg(cx.theme().muted)
                            .px_3()
                            .py_1()
                            .cursor_pointer()
                            .child(if enabled { "On" } else { "Off" })
                            .on_click(cx.listener(move |_, _, _, cx| {
                                updater::set_automatic(!enabled);
                                cx.notify();
                            }))
                    )
                    .into_any_element()
            );
        }
        for (name, key) in [
            ("Focus mode", "⇧F"),
            ("Command Palette", "K"),
            ("Settings", ","),
            ("New document", "N"),
            ("New window", "⇧N"),
            ("Quick Open", "P"),
            ("Open file", "O"),
            ("Open folder", "⇧O"),
            ("Save", "S"),
            ("Save as", "⇧S"),
            ("Close tab", "W"),
            ("Reopen closed tab", "⇧T"),
            ("Pin or unpin tab", "⇧P"),
            ("Previous / next tab", "⌥← / →"),
            ("Move tab left / right", "⌥⇧← / →"),
            ("Toggle sidebar", "⌥S"),
            ("Editor / split / preview", "1 / 2 / 3"),
            ("Find", "F"),
            ("Find and replace", "⌥F"),
            ("Find in project", "⌥⇧F"),
            ("Next / previous match", "G / ⇧G"),
            ("Bold / italic / inline code", "B / I / E"),
            ("Underline / strikethrough", "U / ⇧X"),
            ("Code block", "⌥E"),
            ("Heading 1–6 / paragraph", "⌥1–6 / ⌥0"),
            ("Bullet / numbered / task list", "⇧8 / ⇧7 / ⇧9"),
            ("Blockquote", "⌥Q"),
            ("Link / image", "⌥K / ⌥⇧K"),
            ("Table / rule / table of contents", "⌥T / ⌥R / ⌥C"),
            ("Larger / smaller text", "= / −"),
            ("Undo", "Z"),
            ("Redo", "⇧Z"),
            ("Quit", "Q"),
        ] {
            let key = if cfg!(target_os = "macos") {
                format!("⌘{key}")
            } else {
                format!("Ctrl+{}", key.replace('⌥', "Alt+").replace('⇧', "Shift+"))
            };
            row!(
                Keys,
                &format!("keyboard shortcuts {name} {key}"),
                h_flex().justify_between().w_full().child(name).child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(t.muted)
                        .text_xs()
                        .child(key)
                )
            );
        }
        body.when(count == 0, |b| b.child("No matching settings"))
    }
}
impl Render for Preferences {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let prefs = self.prefs;
        let q = self.search.read(cx).value().trim().to_lowercase();
        let t = cx.theme();
        let hover = t.background.mix_oklab(t.foreground, 0.91);
        let mut nav = v_flex()
            .w(px(184.))
            .h_full()
            .flex_shrink_0()
            .p_3()
            .gap_1()
            .bg(t.muted)
            .border_r_1()
            .border_color(t.border)
            .child(div().mb_3().child(Input::new(&self.search).cleanable(true)));
        for (section, label, icon) in [
            (Section::Appearance, "Appearance", IconName::Eye),
            (Section::Text, "Text & Layout", IconName::Settings),
            (Section::Files, "Files", IconName::File),
            (Section::Keys, "Shortcuts", IconName::Ellipsis),
        ] {
            nav = nav.child(
                h_flex()
                    .id(label)
                    .w_full()
                    .h(px(35.))
                    .px_2()
                    .gap_2()
                    .rounded_md()
                    .cursor_pointer()
                    .when(q.is_empty() && self.section == section, |b| {
                        b.bg(t.background)
                            .shadow_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .hover(move |b| b.bg(hover))
                    .child(Icon::new(icon).size(px(16.)))
                    .child(label)
                    .on_click(cx.listener(move |v, _, w, cx| {
                        v.section = section;
                        v.search.update(cx, |s, cx| s.set_value("", w, cx));
                        // A field of the previous section would keep the focus while hidden.
                        v.search.focus_handle(cx).focus(w, cx);
                        v.scroll.scroll_to_top_of_item(0);
                        cx.notify();
                    })),
            );
        }
        h_flex()
            .size_full()
            .text_sm()
            .text_color(t.foreground)
            .bg(t.background)
            .on_action(cx.listener(|v, cmd: &Command, w, cx| match cmd.0 {
                Op::Close => w.remove_window(),
                #[cfg(target_os = "macos")]
                Op::CheckUpdates => updater::check(),
                Op::Preferences => v.search.focus_handle(cx).focus(w, cx),
                op @ (Op::About | Op::Quit) => {
                    let parent = v.parent;
                    let owner = v.owner.clone();
                    cx.defer(move |cx| {
                        _ = parent.update(cx, |_, w, cx| {
                            w.activate_window();
                            _ = owner.update(cx, |d, cx| d.run(op, w, cx));
                        });
                    });
                }
                _ => cx.propagate(),
            }))
            .child(nav)
            .child(
                div()
                    .id("options")
                    .track_scroll(&self.scroll)
                    .flex_1()
                    .h_full()
                    .overflow_y_scroll()
                    .child(self.content(prefs, &q, cx)),
            )
    }
}
