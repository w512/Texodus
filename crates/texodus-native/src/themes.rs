use super::*;
use gpui_component::{ThemeConfig, ThemeRegistry};
use std::rc::Rc;
use texodus_core::settings::{Scheme, Typeface};

pub(super) fn init(cx: &mut App) {
    let registry = ThemeRegistry::global_mut(cx);
    for json in [
        include_str!("../../../assets/themes/texodus.json"),
        include_str!("../../../assets/themes/gpui/ayu.json"),
        include_str!("../../../assets/themes/gpui/catppuccin.json"),
        include_str!("../../../assets/themes/gpui/everforest.json"),
        include_str!("../../../assets/themes/gpui/flexoki.json"),
        include_str!("../../../assets/themes/gpui/gruvbox.json"),
        include_str!("../../../assets/themes/gpui/hybrid.json"),
        include_str!("../../../assets/themes/gpui/macos-classic.json"),
        include_str!("../../../assets/themes/gpui/mellifluous.json"),
        include_str!("../../../assets/themes/gpui/molokai.json"),
        include_str!("../../../assets/themes/gpui/solarized.json"),
    ] {
        registry
            .load_themes_from_str(json)
            .expect("Invalid bundled theme");
    }
}

pub(super) struct Family {
    pub scheme: Scheme,
    pub label: &'static str,
    light: &'static str,
    dark: &'static str,
}

const fn family(
    scheme: Scheme,
    label: &'static str,
    light: &'static str,
    dark: &'static str,
) -> Family {
    Family {
        scheme,
        label,
        light,
        dark,
    }
}

pub(super) const NATIVE: Family = family(Scheme::Native, "Native", "", "");
pub(super) const TEXODUS: &[Family] = &[
    family(
        Scheme::Default,
        "Default",
        "Texodus Default Light",
        "Texodus Default Dark",
    ),
    family(
        Scheme::Solarized,
        "Solarized",
        "Texodus Solarized Light",
        "Texodus Solarized Dark",
    ),
    family(
        Scheme::Nord,
        "Nord",
        "Texodus Nord Light",
        "Texodus Nord Dark",
    ),
    family(
        Scheme::Monokai,
        "Monokai",
        "Texodus Monokai Light",
        "Texodus Monokai Dark",
    ),
    family(
        Scheme::Dracula,
        "Dracula",
        "Texodus Dracula Light",
        "Texodus Dracula Dark",
    ),
    family(
        Scheme::GitHub,
        "GitHub",
        "Texodus GitHub Light",
        "Texodus GitHub Dark",
    ),
    family(
        Scheme::Catppuccin,
        "Catppuccin",
        "Texodus Catppuccin Light",
        "Texodus Catppuccin Dark",
    ),
    family(
        Scheme::Everforest,
        "Everforest",
        "Texodus Everforest Light",
        "Texodus Everforest Dark",
    ),
    family(
        Scheme::Matrix,
        "Matrix",
        "Texodus Matrix Light",
        "Texodus Matrix Dark",
    ),
    family(
        Scheme::Gruvbox,
        "Gruvbox",
        "Texodus Gruvbox Light",
        "Texodus Gruvbox Dark",
    ),
];
pub(super) const COMPONENT: &[Family] = &[
    family(Scheme::KitAyu, "Ayu", "Ayu Light", "Ayu Dark"),
    family(
        Scheme::KitCatppuccin,
        "Catppuccin",
        "Catppuccin Latte",
        "Catppuccin Mocha",
    ),
    family(
        Scheme::KitEverforest,
        "Everforest",
        "Everforest Light",
        "Everforest Dark",
    ),
    family(
        Scheme::KitFlexoki,
        "Flexoki",
        "Flexoki Light",
        "Flexoki Dark",
    ),
    family(
        Scheme::KitGruvbox,
        "Gruvbox",
        "Gruvbox Light",
        "Gruvbox Dark",
    ),
    family(Scheme::KitHybrid, "Hybrid", "Hybrid Light", "Hybrid Dark"),
    family(
        Scheme::KitMac,
        "macOS Classic",
        "macOS Classic Light",
        "macOS Classic Dark",
    ),
    family(
        Scheme::KitMellifluous,
        "Mellifluous",
        "Mellifluous Light",
        "Mellifluous Dark",
    ),
    family(
        Scheme::KitMolokai,
        "Molokai",
        "Molokai Light",
        "Molokai Dark",
    ),
    family(
        Scheme::KitSolarized,
        "Solarized",
        "Solarized Light",
        "Solarized Dark",
    ),
];

impl Family {
    fn pair(&self, cx: &App) -> (Rc<ThemeConfig>, Rc<ThemeConfig>) {
        let r = ThemeRegistry::global(cx);
        if self.scheme == Scheme::Native {
            (
                r.default_light_theme().clone(),
                r.default_dark_theme().clone(),
            )
        } else {
            let get = |key: &str| r.themes().get(key).expect("Missing bundled theme").clone();
            (get(self.light), get(self.dark))
        }
    }
    pub fn swatch(&self, cx: &App) -> [Hsla; 3] {
        let (light, dark) = self.pair(cx);
        let mut t = Theme::default();
        t.apply_config(if cx.theme().is_dark() { &dark } else { &light });
        [t.background, t.primary, t.foreground]
    }
}
pub(super) fn select(scheme: Scheme, cx: &mut App) {
    let family = TEXODUS
        .iter()
        .chain(COMPONENT)
        .find(|f| f.scheme == scheme)
        .unwrap_or(&NATIVE);
    let pair = family.pair(cx);
    let theme = Theme::global_mut(cx);
    (theme.light_theme, theme.dark_theme) = pair;
}
pub(super) fn font(face: Typeface, cx: &App) -> SharedString {
    match face {
        Typeface::System => cx.theme().font_family.clone(),
        Typeface::Mono => cx.theme().mono_font_family.clone(),
        Typeface::Serif => if cfg!(target_os = "macos") {
            "Georgia"
        } else {
            "DejaVu Serif"
        }
        .into(),
        Typeface::Courier => if cfg!(target_os = "linux") {
            "Liberation Mono"
        } else {
            "Courier New"
        }
        .into(),
    }
}
