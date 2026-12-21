use super::*;
use std::sync::Arc;

const NOTICES: &[(&str, &str)] = &[
    (
        "GPUI",
        include_str!("../../../assets/licenses/GPUI-LICENSE.txt"),
    ),
    (
        "GPUI Component",
        include_str!("../../../vendor/gpui-component/LICENSE-APACHE"),
    ),
    (
        "Themes",
        include_str!("../../../assets/themes/gpui/LICENSE-APACHE"),
    ),
    #[cfg(target_os = "macos")]
    (
        "Sparkle",
        include_str!("../../../assets/licenses/Sparkle-LICENSE.txt"),
    ),
    ("Markdown", include_str!("../../../vendor/markdown/license")),
    (
        "Mermaid",
        include_str!("../../../assets/licenses/mermaid-rs-renderer.txt"),
    ),
    (
        "LaTeX",
        include_str!("../../../assets/licenses/latex-rust/latex-rust-LICENSE-MIT"),
    ),
    (
        "LaTeX notices",
        include_str!("../../../assets/licenses/latex-rust/latex-rust-NOTICE"),
    ),
    (
        "Math fonts",
        include_str!("../../../assets/licenses/latex-rust/latex-rust-OFL.txt"),
    ),
    (
        "Typst assets",
        include_str!("../../../assets/licenses/typst/Typst-Assets-LICENSE.txt"),
    ),
    (
        "Typst notices",
        include_str!("../../../assets/licenses/typst/Typst-Assets-NOTICE.txt"),
    ),
];

struct About {
    focus: FocusHandle,
    icon: Arc<Image>,
    selected: usize,
    parent: AnyWindowHandle,
    owner: WeakEntity<Desk>,
}
impl Desk {
    pub(super) fn about(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(window) = self.about_window
            && window.update(cx, |_, w, _| w.activate_window()).is_ok()
        {
            return;
        }
        let parent = w.window_handle();
        let owner = cx.weak_entity();
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some("About Texodus".into()),
                ..Default::default()
            }),
            window_bounds: Some(WindowBounds::centered(size(px(620.), px(464.)), cx)),
            window_min_size: Some(size(px(460.), px(330.))),
            focus: !cx.global::<windows::Windows>().smoke,
            ..Default::default()
        };
        match cx.open_window(options, move |w, cx| {
            let focus = cx.focus_handle();
            focus.focus(w, cx);
            let about = cx.new(|_| About {
                focus,
                owner,
                parent,
                selected: 0,
                icon: Arc::new(Image::from_bytes(
                    ImageFormat::Png,
                    include_bytes!("../../../assets/icon-128.png").to_vec(),
                )),
            });
            cx.new(|cx| Root::new(about, w, cx))
        }) {
            Ok(h) => self.about_window = Some(h.into()),
            Err(e) => {
                self.message = Some(format!("Unable to open About Texodus · {e}"));
                cx.notify();
            }
        }
    }
}

impl Render for About {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        let muted = t.muted;
        let fg = t.foreground;
        let secondary = t.muted_foreground;
        let border = t.border;
        let version = format!(
            "Version {}  ·  Build {}  ·  {}",
            env!("CARGO_PKG_VERSION"),
            include_str!("../build-number").trim(),
            match (std::env::consts::OS, std::env::consts::ARCH) {
                ("macos", "aarch64") => "Apple Silicon",
                (_, arch) => arch,
            }
        );
        let (label, notice) = NOTICES[self.selected];
        v_flex()
            .size_full()
            .track_focus(&self.focus)
            .bg(t.background)
            .text_color(fg)
            .text_sm()
            .on_action(cx.listener(|_, _: &gpui_component::input::Escape, w, _| w.remove_window()))
            .on_action(cx.listener(|v, cmd: &Command, w, cx| match cmd.0 {
                Op::Close => w.remove_window(),
                #[cfg(target_os = "macos")]
                Op::CheckUpdates => updater::check(),
                Op::About => w.activate_window(),
                op @ (Op::Quit | Op::Preferences) => {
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
            .child(
                h_flex()
                    .p_5()
                    .gap_4()
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(border)
                    .child(img(self.icon.clone()).size(px(76.)))
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(px(25.))
                                            .font_weight(FontWeight::BOLD)
                                            .child(NAME),
                                    )
                                    .child(
                                        div()
                                            .bg(muted)
                                            .rounded_md()
                                            .px_2()
                                            .py_1()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("BETA"),
                                    ),
                            )
                            .child(div().text_color(secondary).child(version)),
                    ),
            )
            .child(
                h_flex()
                    .items_start()
                    .min_h_0()
                    .flex_1()
                    .child(
                        v_flex()
                            .id("licenses")
                            .w(px(166.))
                            .flex_shrink_0()
                            .h_full()
                            .overflow_y_scroll()
                            .p_2()
                            .gap_1()
                            .border_r_1()
                            .border_color(border)
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px_2()
                                    .py_1()
                                    .text_xs()
                                    .text_color(secondary)
                                    .child("Licenses & notices"),
                            )
                            .children(NOTICES.iter().enumerate().map(|(i, (name, _))| {
                                div()
                                    .id(i)
                                    .flex_shrink_0()
                                    .rounded_md()
                                    .px_2()
                                    .py_1()
                                    .cursor_pointer()
                                    .when(i == self.selected, |b| {
                                        b.bg(muted).font_weight(FontWeight::SEMIBOLD)
                                    })
                                    .hover(move |b| b.bg(muted))
                                    .child(*name)
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        v.selected = i;
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(
                        div()
                            .id(("notice", self.selected))
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_y_scroll()
                            .p_4()
                            .child(div().font_weight(FontWeight::SEMIBOLD).mb_2().child(label))
                            .child(div().text_size(px(12.)).line_height(px(18.)).child(notice)),
                    ),
            )
    }
}
