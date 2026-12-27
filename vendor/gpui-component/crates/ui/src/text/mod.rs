mod document;
mod format;
mod inline;
mod inline_flow;
mod markdown_ext;
mod node;
pub(crate) mod selection;
mod state;
mod style;
mod text_view;
mod utils;
mod window_selection;

use gpui::{App, ElementId, IntoElement, RenderOnce, SharedString, Window};
pub use markdown_ext::*;
pub use state::*;
pub use style::*;
pub use text_view::*;
pub(crate) use window_selection::TextSelectionController;
pub(crate) use window_selection::WindowTextSelection;

pub(crate) fn init(cx: &mut App) {
    state::init(cx);
}

/// Create a new markdown text view with code location as id.
#[track_caller]
pub fn markdown(source: impl Into<SharedString>) -> TextView {
    let id: ElementId = ElementId::CodeLocation(*std::panic::Location::caller());
    TextView::markdown(id, source)
}

/// Create a new html text view with code location as id.
#[track_caller]
pub fn html(source: impl Into<SharedString>) -> TextView {
    let id: ElementId = ElementId::CodeLocation(*std::panic::Location::caller());
    TextView::html(id, source)
}

#[derive(IntoElement, Clone)]
pub enum Text {
    String(SharedString),
    TextView(Box<TextView>),
}

impl From<SharedString> for Text {
    fn from(s: SharedString) -> Self {
        Self::String(s)
    }
}

impl From<&str> for Text {
    fn from(s: &str) -> Self {
        Self::String(SharedString::from(s.to_string()))
    }
}

impl From<String> for Text {
    fn from(s: String) -> Self {
        Self::String(s.into())
    }
}

impl From<TextView> for Text {
    fn from(e: TextView) -> Self {
        Self::TextView(Box::new(e))
    }
}

impl Text {
    /// Set the style for [`TextView`].
    ///
    /// Do nothing if this is `String`.
    pub fn style(self, style: TextViewStyle) -> Self {
        match self {
            Self::String(s) => Self::String(s),
            Self::TextView(e) => Self::TextView(Box::new(e.style(style))),
        }
    }

    /// Get the text content.
    pub(crate) fn get_text(&self, cx: &App) -> SharedString {
        match self {
            Self::String(s) => s.clone(),
            Self::TextView(view) => {
                if let Some(state) = &view.state {
                    state.read(cx).source()
                } else {
                    SharedString::default()
                }
            }
        }
    }
}

impl RenderOnce for Text {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        match self {
            Self::String(s) => s.into_any_element(),
            Self::TextView(e) => e.into_any_element(),
        }
    }
}

/// Optional application link routing, including document-local anchors.
pub struct LinkHandler(pub std::rc::Rc<dyn Fn(&str, &mut gpui::Window, &mut gpui::App) -> bool>);
impl gpui::Global for LinkHandler {}
pub(crate) fn open_link(url: &str, window: &mut gpui::Window, cx: &mut gpui::App) {
    let handler = cx.try_global::<LinkHandler>().map(|h| h.0.clone());
    if handler.is_some_and(|h| h(url, window, cx)) {
        return;
    }
    cx.open_url(url);
}

/// Task callback: the ListItem's starting byte offset and its current checked value.
/// Text to mark over the rendered content, such as search results.
pub struct TextMarks {
    /// Byte ranges to mark in one run of rendered text.
    pub find: Box<dyn Fn(&str) -> Vec<std::ops::Range<usize>>>,
    pub color: gpui::Hsla,
    /// The current mark, counted from the start of the view, and its color.
    pub active: Option<(usize, gpui::Hsla)>,
    /// Receives the window bounds of the current mark on every paint.
    pub on_active: Box<dyn Fn(gpui::Bounds<gpui::Pixels>, &mut Window, &mut App)>,
}

/// Receives a source line of the prepared AST and the window bounds of the row that shows its
/// start. Lines are reported in ascending order on every paint, each one once.
pub type LineHandlerFn = dyn Fn(usize, gpui::Bounds<gpui::Pixels>);
/// Starts of source lines in rendered text: byte offsets and line numbers.
pub(crate) type LineStarts = Vec<(usize, usize)>;
/// Add the lines that `text` starts when it is appended to `before`.
pub(crate) fn add_line_starts(
    lines: &mut LineStarts,
    before: &str,
    text: &str,
    line: Option<usize>,
) {
    let Some(line) = line else {
        return;
    };
    if before.is_empty() || before.ends_with('\n') {
        lines.push((before.len(), line));
    }
    let breaks = text.match_indices('\n').enumerate();
    lines.extend(
        breaks
            .filter(|(_, (at, _))| at + 1 < text.len())
            .map(|(ix, (at, _))| (before.len() + at + 1, line + ix + 1)),
    );
}
pub type TaskHandlerFn = dyn Fn(usize, bool, &mut Window, &mut App) + Send + Sync;
/// Applications may resolve every Markdown image to validated, local image bytes.
pub struct ImageHandler(
    pub std::sync::Arc<dyn Fn(&str, &App) -> Option<std::sync::Arc<gpui::Image>> + Send + Sync>,
);
impl gpui::Global for ImageHandler {}
pub(crate) fn image_source(url: &gpui::SharedUri, cx: &App) -> gpui::ImageSource {
    if let Some(handler) = cx.try_global::<ImageHandler>() {
        return handler.0(url.as_ref(), cx)
            .unwrap_or_else(|| {
                std::sync::Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, Vec::new()))
            })
            .into();
    }
    url.clone().into()
}

/// Intrinsic size and distance from the top to the baseline, in font ems.
#[derive(Clone, Copy, Debug)]
pub struct InlineImageMetrics {
    pub width: f32,
    pub height: f32,
    pub baseline: f32,
}
pub struct InlineImageMetricsHandler(pub fn(&str, &App) -> Option<InlineImageMetrics>);
impl gpui::Global for InlineImageMetricsHandler {}
fn inline_metrics(url: &gpui::SharedUri, cx: &App) -> Option<InlineImageMetrics> {
    cx.try_global::<InlineImageMetricsHandler>()
        .and_then(|h| (h.0)(url.as_ref(), cx))
}
