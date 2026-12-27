use super::*;
use gpui_component::RopeExt as _;
use gpui_component::text::markdown_ast::{self as ast, Node};
use gpui_component::{
    highlighter::HighlightTheme,
    menu::{ContextMenuExt, PopupMenuItem},
    text::{PreparedMarkdown, TextView},
};
use std::{
    collections::HashMap,
    io::{Cursor, Read},
    path::Path,
    sync::{Arc, Weak},
    time::{Duration, SystemTime},
};
use texodus_core::{
    document::Block,
    preview::{self, Extra, MAX_BYTES, Preview},
};

#[derive(Default)]
pub(super) struct Images(pub HashMap<String, Weak<gpui::Image>>);
impl Global for Images {}
#[derive(Default)]
pub(super) struct InlineImages(pub HashMap<String, Weak<svg::Diagram>>);
impl Global for InlineImages {}
#[derive(Clone)]
struct Resource {
    image: Result<Arc<gpui::Image>, String>,
    key: String,
    signature: Option<(u64, SystemTime)>,
    pixels: u64,
}
#[derive(Clone)]
struct Prepared {
    view: Arc<std::sync::OnceLock<Arc<PreparedMarkdown>>>,
    ast: Arc<Node>,
    media: Vec<String>,
}
#[derive(Default)]
pub(super) struct Page {
    pub model: Preview,
    pub stamp: Option<Stamp>,
    images: HashMap<String, Resource>,
    prepared: HashMap<u64, Prepared>,
    diagrams: HashMap<u64, Result<Arc<svg::Diagram>, String>>,
    diagram_cache: svg::Cache,
    inline: HashMap<String, Arc<svg::Diagram>>,
    theme: Option<Arc<HighlightTheme>>,
    base: Option<PathBuf>,
    pub reused: usize,
}

pub(super) fn load_image(
    file: Option<&Path>,
    raw: &str,
    budget: &mut u64,
) -> Result<(Arc<gpui::Image>, u64), String> {
    let path = preview::image_path(file, raw)?;
    let svg = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"));
    let limit = if svg { 1_000_000 } else { MAX_BYTES };
    let meta = path.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > limit {
        return Err("Expected an image within the size limit".into());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err("Image exceeds size limit".into());
    }
    if svg {
        let raster = svg::local(&bytes)?;
        let pixels = raster.width as u64 * raster.height as u64;
        *budget = budget
            .checked_sub(pixels)
            .ok_or("Image pixel limit exceeded")?;
        return Ok((raster.image.clone(), pixels));
    }
    let kind = image::guess_format(&bytes).map_err(|e| e.to_string())?;
    let format = match kind {
        image::ImageFormat::Png => gpui::ImageFormat::Png,
        image::ImageFormat::Jpeg => gpui::ImageFormat::Jpeg,
        _ => return Err("Expected PNG or JPEG".into()),
    };
    let (width, height) = image::ImageReader::with_format(Cursor::new(&bytes), kind)
        .into_dimensions()
        .map_err(|e| e.to_string())?;
    let pixels = u64::from(width) * u64::from(height);
    if !preview::dimensions_ok(width, height) || pixels > *budget {
        return Err("Image pixel limit exceeded".into());
    }
    *budget -= pixels;
    let decoded = image::load_from_memory_with_format(&bytes, kind).map_err(|e| e.to_string())?;
    // Pass a single frame, without metadata, to the native image cache.
    let mut encoded = Cursor::new(Vec::new());
    decoded
        .write_to(&mut encoded, kind)
        .map_err(|e| e.to_string())?;
    Ok((
        Arc::new(gpui::Image::from_bytes(format, encoded.into_inner())),
        pixels,
    ))
}

fn resource_signature(file: Option<&Path>, raw: &str) -> Option<(u64, SystemTime)> {
    let path = preview::image_path(file, raw).ok()?;
    let meta = path.metadata().ok()?;
    Some((meta.len(), meta.modified().ok()?))
}
fn project_images(
    node: &mut Node,
    images: &HashMap<String, Resource>,
    inline: &HashMap<String, Arc<svg::Diagram>>,
) {
    if let Node::InlineMath(math) = node {
        let value = format!("${}$", math.value);
        *node = if let Some(info) = inline.get(&math.value).and_then(|d| d.inline.as_ref()) {
            Node::Image(ast::Image {
                url: info.key.clone(),
                alt: value,
                title: None,
                position: math.position.clone(),
            })
        } else {
            Node::InlineCode(ast::InlineCode {
                value,
                position: math.position.clone(),
            })
        };
        return;
    }
    if let Node::Image(image) = node {
        if let Some(resource) = images.get(&image.url) {
            match &resource.image {
                Ok(_) => image.url = resource.key.clone(),
                Err(error) => {
                    *node = Node::Text(ast::Text {
                        value: format!("{} · {error}", image.alt),
                        position: image.position.clone(),
                    })
                }
            }
        } else {
            *node = Node::Text(ast::Text {
                value: format!("{} · Too many images", image.alt),
                position: image.position.clone(),
            });
        }
    }
    if let Some(children) = node.children_mut() {
        for child in children {
            project_images(child, images, inline)
        }
    }
}
#[cfg(feature = "smoke")]
impl Page {
    pub(super) fn inline_key(&self, source: &str) -> Option<&str> {
        Some(&self.inline.get(source)?.inline.as_ref()?.key)
    }
    pub(super) fn image_loaded(&self, raw: &str) -> bool {
        self.images.get(raw).is_some_and(|r| r.image.is_ok())
    }
    #[cfg(feature = "smoke")]
    pub(super) fn image_key(&self, raw: &str) -> Option<&str> {
        self.images.get(raw).map(|r| r.key.as_str())
    }
}
impl Page {
    #[cfg(feature = "smoke")]
    pub(super) fn diagram(&self, index: usize) -> Option<&Result<Arc<svg::Diagram>, String>> {
        self.diagrams.get(&self.model.blocks.get(index)?.id)
    }
    fn build(
        model: Preview,
        stamp: Stamp,
        file: Option<PathBuf>,
        theme: Arc<HighlightTheme>,
        previous: &Self,
        prepare: bool,
    ) -> Self {
        let base = file
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        let mut page = Self {
            model,
            stamp: Some(stamp),
            base,
            ..Default::default()
        };
        if !prepare {
            return page;
        }
        let mut budget = preview::MAX_PIXELS;
        for extra in page.model.blocks.iter().flat_map(|b| &b.extras) {
            if let Extra::Image(_, raw) = extra
                && page.images.len() < 32
                && !page.images.contains_key(raw)
            {
                let signature = resource_signature(file.as_deref(), raw);
                let old = previous.images.get(raw).filter(|r| {
                    previous.base == page.base
                        && r.signature == signature
                        && r.image.is_ok()
                        && r.pixels <= budget
                });
                let resource = if let Some(old) = old {
                    budget -= old.pixels;
                    old.clone()
                } else {
                    let result = load_image(file.as_deref(), raw, &mut budget);
                    let pixels = result.as_ref().map(|(_, pixels)| *pixels).unwrap_or(0);
                    static NEXT: std::sync::atomic::AtomicU64 =
                        std::sync::atomic::AtomicU64::new(1);
                    Resource {
                        image: result.map(|(image, _)| image),
                        pixels,
                        signature,
                        key: format!(
                            "texodus-image:{}",
                            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                        ),
                    }
                };
                page.images.insert(raw.clone(), resource);
            }
        }
        let same_theme = previous
            .theme
            .as_ref()
            .is_some_and(|t| Arc::ptr_eq(t, &theme));
        for block in &page.model.blocks {
            if let Node::Root(root) = block.ast.as_ref()
                && let [Node::Code(code)] = root.children.as_slice()
                && (block.display_math
                    || code
                        .lang
                        .as_deref()
                        .is_some_and(|lang| lang.eq_ignore_ascii_case("mermaid")))
            {
                let diagram = page.diagram_cache.get(
                    if block.display_math {
                        svg::Kind::Formula
                    } else {
                        svg::Kind::Mermaid
                    },
                    &previous.diagram_cache,
                    &code.value,
                    theme.appearance.is_dark(),
                );
                let rendered = diagram.is_ok();
                page.diagrams.insert(block.id, diagram);
                if rendered {
                    continue;
                }
            }
            for extra in &block.extras {
                if let Extra::InlineMath(source) = extra
                    && !page.inline.contains_key(source)
                    && let Ok(image) = page.diagram_cache.get(
                        svg::Kind::Inline,
                        &previous.diagram_cache,
                        source,
                        theme.appearance.is_dark(),
                    )
                {
                    page.inline.insert(source.clone(), image);
                }
            }
            let media = block
                .extras
                .iter()
                .filter_map(|e| {
                    if let Extra::Image(_, raw) = e {
                        page.images.get(raw).map(|r| r.key.clone())
                    } else if let Extra::InlineMath(source) = e {
                        page.inline
                            .get(source)
                            .and_then(|d| d.inline.as_ref())
                            .map(|info| info.key.clone())
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>();
            let prepared = if let Some(old) = previous
                .prepared
                .get(&block.id)
                .filter(|p| same_theme && Arc::ptr_eq(&p.ast, &block.ast) && p.media == media)
            {
                page.reused += 1;
                old.clone()
            } else {
                // Keep syntax highlighting and complex media on the worker. Plain rows
                // outside the viewport need no second copy in GPUI's display format.
                let view = Arc::new(std::sync::OnceLock::new());
                if page.model.blocks.len() <= 512
                    || block.source.len() > 2048
                    || !block.extras.is_empty()
                    || block.source.contains("~~~")
                    || block.source.contains("\x60\x60\x60")
                {
                    let mut ast = (*block.ast).clone();
                    project_images(&mut ast, &page.images, &page.inline);
                    _ = view.set(Arc::new(PreparedMarkdown::from_ast(ast, &theme)));
                }
                Prepared {
                    view,
                    ast: block.ast.clone(),
                    media,
                }
            };
            page.prepared.insert(block.id, prepared);
        }
        page.theme = Some(theme);
        page
    }
}
impl Pane {
    pub fn release_heavy_preview(&mut self) {
        if self
            .index
            .as_ref()
            .is_some_and(|(_, idx)| idx.headings.len() > 512)
        {
            self.index = None
        }
        if self.page.model.blocks.len() > 512
            || self.page.model.limited
            || self.page.model.source_bytes > 256000
            || !self.page.images.is_empty()
            || !self.page.diagrams.is_empty()
            || !self.page.inline.is_empty()
        {
            self.page = Arc::default();
            self.rendered = None;
        }
    }
}
struct ParsePermit(Arc<std::sync::atomic::AtomicBool>);
impl Drop for ParsePermit {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::Release);
    }
}
impl Desk {
    pub(super) fn refresh_resources(&mut self, cx: &mut Context<Self>) {
        if self.tabs.current().view.page.images.is_empty() {
            return;
        }
        self.tabs.get_mut(self.tabs.active).unwrap().view.rendered = None;
        self.refresh(cx);
    }
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.job = None;
        let doc = self.tabs.current();
        let stamp = doc.stamp;
        let theme = cx.theme().highlight_theme.clone();
        let file = doc.disk.as_ref().map(|f| f.path.clone());
        let base = file
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf);
        let prepare = self.prefs.layout != Layout::Editor;
        let previous = doc.view.page.clone();
        let current = previous.stamp == Some(stamp);
        let ready = doc.view.rendered == Some(stamp)
            && previous
                .theme
                .as_ref()
                .is_some_and(|t| Arc::ptr_eq(t, &theme))
            && previous.base == base;
        let index_current = doc.view.index.as_ref().is_some_and(|(s, _)| *s == stamp);
        if current && index_current && (!prepare || ready) {
            return;
        }
        let input = doc.view.input.clone();
        let gate = self.preview_gate.clone();
        self.job = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let Ok(text) = this.update(cx, |_, cx| input.read(cx).text().clone()) else {
                return;
            };
            let executor = cx.background_executor().clone();
            let (summary, page) = cx
                .background_executor()
                .spawn(async move {
                    while gate
                        .compare_exchange(
                            false,
                            true,
                            std::sync::atomic::Ordering::Acquire,
                            std::sync::atomic::Ordering::Relaxed,
                        )
                        .is_err()
                    {
                        executor.timer(Duration::from_millis(20)).await;
                    }
                    let _permit = ParsePermit(gate);
                    let source = text.to_string();
                    let model = if current {
                        previous.model.clone()
                    } else {
                        Preview::live(&source, &previous.model)
                    };
                    let summary = texodus_core::outline::Index::from_model(&source, &model);
                    (
                        summary,
                        Page::build(model, stamp, file, theme, &previous, prepare),
                    )
                })
                .await;
            _ = this.update_in(cx, |desk, w, cx| {
                if !desk.tabs.valid(stamp) || desk.tabs.active != stamp.id {
                    return;
                }
                let resources = cx.global_mut::<Images>();
                resources.0.retain(|_, image| image.strong_count() > 0);
                for resource in page.images.values() {
                    if let Ok(image) = &resource.image {
                        resources
                            .0
                            .insert(resource.key.clone(), Arc::downgrade(image));
                    }
                }
                let formulas = cx.global_mut::<InlineImages>();
                formulas.0.retain(|_, d| d.strong_count() > 0);
                for image in page.inline.values() {
                    if let Some(info) = &image.inline {
                        formulas.0.insert(info.key.clone(), Arc::downgrade(image));
                    }
                }
                let pane = &mut desk.tabs.get_mut(stamp.id).unwrap().view;
                pane.index = Some((stamp, summary));
                let theme_changed = match (&pane.page.theme, &page.theme) {
                    (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
                    (None, None) => false,
                    _ => true,
                };
                let old = &pane.page.model.blocks;
                let new = &page.model.blocks;
                let top = pane.scroll.logical_scroll_top();
                if pane.scroll.item_count() != old.len() {
                    pane.scroll.reset(new.len());
                    if !new.is_empty() {
                        pane.scroll.scroll_to(ListOffset {
                            item_ix: top.item_ix.min(new.len() - 1),
                            offset_in_item: top.offset_in_item,
                        });
                    }
                } else {
                    let prefix = old
                        .iter()
                        .zip(new)
                        .take_while(|(a, b)| a.id == b.id)
                        .count();
                    let suffix = old[prefix..]
                        .iter()
                        .rev()
                        .zip(new[prefix..].iter().rev())
                        .take_while(|(a, b)| a.id == b.id)
                        .count();
                    let old_top = old.get(top.item_ix).map(|b| (b.id, b.bytes.start));
                    pane.scroll
                        .splice(prefix..old.len() - suffix, new.len() - prefix - suffix);
                    // The same block is taller or shorter when blank lines beside it change.
                    let moved = new.len() as isize - old.len() as isize;
                    for (ix, block) in new.iter().enumerate() {
                        let was = if ix < prefix {
                            ix
                        } else if ix >= new.len() - suffix {
                            (ix as isize - moved) as usize
                        } else {
                            continue;
                        };
                        if (old[was].before, old[was].after) != (block.before, block.after) {
                            pane.scroll.remeasure_items(ix..ix + 1);
                        }
                    }
                    if let Some((id, byte)) = old_top
                        && !new.iter().any(|b| b.id == id)
                        && let Some(ix) = new.iter().position(|b| b.bytes.contains(&byte))
                    {
                        pane.scroll.scroll_to(ListOffset {
                            item_ix: ix,
                            offset_in_item: top.offset_in_item,
                        });
                    }
                }
                if theme_changed && prepare {
                    pane.scroll.remeasure();
                }
                if prepare
                    && !new.is_empty()
                    && let Some(mut pos) = pane.pending_preview.take()
                {
                    pos.item_ix = pos.item_ix.min(new.len() - 1);
                    pane.scroll.scroll_to(pos);
                    pane.preview_drives = true;
                }
                pane.rendered = prepare.then_some(stamp);
                pane.page = Arc::new(page);
                // The editor may have scrolled while this page was being prepared.
                desk.sync(stamp.id, w, cx);
                cx.notify();
            });
        }));
    }
    pub(super) fn toggle_task(
        &mut self,
        stamp: Stamp,
        item: usize,
        checked: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.current().stamp != stamp {
            return;
        }
        let doc = self.tabs.current();
        let Some(task) = doc
            .view
            .page
            .model
            .blocks
            .iter()
            .flat_map(|b| &b.tasks)
            .find(|t| t.item == item && t.checked == checked)
            .cloned()
        else {
            return;
        };
        let input = doc.view.input.clone();
        if input.update(cx, |s, cx| s.marked_text_range(w, cx).is_some()) {
            return;
        }
        let state = input.read(cx);
        if let Some(mut edit) = texodus_core::document::toggle_task(&state.value(), &task) {
            edit.selection = state.selected_range();
            let pane = &mut self.tabs.get_mut(stamp.id).unwrap().view;
            pane.preview_drives = true;
            pane.keep_preview_change = true;
            self.apply_edit(edit, w, cx);
            let focus = self.document_focus(cx);
            w.defer(cx, move |w, cx| focus.focus(w, cx));
        }
    }
    pub(super) fn select_preview(&self, w: &mut Window, cx: &mut Context<Self>) {
        let pane = &self.tabs.current().view;
        let text = preview_text(&pane.page.model);
        // The focused row may be recycled when scrolling past the viewport.
        self.focus.focus(w, cx);
        Root::update(w, cx, |root, _, cx| root.select_all_prepared(text, cx));
        cx.notify();
    }
    fn preview_panel(&self, body: Div, cx: &Context<Self>) -> AnyElement {
        let doc = self.tabs.current();
        let page = doc.view.page.clone();
        let ready = doc.view.rendered == Some(doc.stamp) && !page.model.blocks.is_empty();
        let input = doc.view.input.clone();
        let layout = self.effective_layout();
        let focus = self.document_focus(cx);
        let panel = body.id("preview-pane").context_menu(move |menu, w, cx| {
            // A left click on a menu item clears the window selection before
            // the handler runs. Capture the preview selection on right click.
            let selected = gpui_component::WindowExt::selected_text(w, cx)
                .trim()
                .to_owned();
            let page = page.clone();
            let input = input.clone();
            let empty = input.read(cx).text().len() == 0;
            let menu = menu
                .action_context(focus.clone())
                .item(
                    PopupMenuItem::new("Copy")
                        .action(Box::new(gpui_component::input::Copy))
                        .disabled(selected.is_empty())
                        .on_click(move |_, _, cx| copy_preview(selected.clone(), cx)),
                )
                .item(
                    PopupMenuItem::new("Copy Preview Text")
                        .disabled(!ready || page.model.limited)
                        .on_click(move |_, _, cx| {
                            let text = preview_text(&page.model);
                            copy_preview(text, cx);
                        }),
                )
                .item(
                    PopupMenuItem::new("Copy Markdown")
                        .disabled(empty)
                        .on_click(move |_, _, cx| {
                            copy_preview(input.read(cx).text().to_string(), cx)
                        }),
                )
                .separator()
                .when(layout == Layout::Preview, |m| {
                    m.menu_with_enable(
                        "Select All",
                        Box::new(gpui_component::input::SelectAll),
                        ready,
                    )
                })
                .menu("Find…", Box::new(Command(Op::Find)))
                .separator()
                .menu("Editor", Box::new(Command(Op::Editor)));
            if layout == Layout::Preview {
                menu.menu("Split View", Box::new(Command(Op::Split)))
            } else {
                menu.menu("Preview Only", Box::new(Command(Op::Preview)))
            }
        });
        div()
            .relative()
            .size_full()
            .child(panel)
            .when_some(self.search_bar(true, cx), |b, bar| b.child(bar))
            .into_any_element()
    }
    fn number_font(&self, cx: &App) -> (Font, Pixels) {
        (
            font(themes::font(self.prefs.editor_font, cx)),
            px(f32::from(self.prefs.preview_font_size())),
        )
    }
    /// Width that line numbers add to the preview column.
    pub(super) fn preview_gutter(&self, cx: &App) -> Pixels {
        if !self.prefs.preview_lines || self.effective_layout() == Layout::Editor {
            return px(0.);
        }
        let lines = self.tabs.current().view.input.read(cx).text().lines_len();
        let digits = lines.to_string().len().max(3);
        let (font, size) = self.number_font(cx);
        let system = cx.text_system();
        let digit = system
            .advance(system.resolve_font(&font), size, '0')
            .map_or(size, |advance| advance.width);
        let numbers = digit * digits as f32 + NUMBER_LEFT + NUMBER_RIGHT;
        // Whole pixels, so equal text also wraps equally in both panes.
        (numbers - column::PREVIEW_SIDE).max(px(0.)).ceil()
    }
    pub(super) fn reader(&self, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        let doc = self.tabs.current();
        let pane = &doc.view;
        let page = pane.page.clone();
        let stamp = doc.stamp;
        let mut body = v_flex().relative().size_full().bg(cx.theme().background);
        let width = self.column_width();
        let gutter = self.writing.panes.gutter;
        let wrap = move |item: AnyElement, before: Pixels, numbers: Option<AnyElement>| {
            div().w_full().flex().justify_center().child(
                div()
                    .w_full()
                    .min_w_0()
                    .when_some(width, |b, width| b.max_w(width + gutter))
                    .pl(column::PREVIEW_SIDE + gutter)
                    .pr(column::PREVIEW_SIDE)
                    .pt(before)
                    .relative()
                    .child(item)
                    // Painted after the text, when the rows of its lines are known.
                    .children(numbers),
            )
        };
        if page.model.limited {
            body = body.child(wrap(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("Some oversized or deeply nested blocks are simplified or hidden. Open the editor for the full text.")
                    .into_any_element(),
                px(0.),
                None,
            ));
        }
        if page.model.blocks.is_empty() {
            if !page.model.limited {
                body = body.py(column::TOP).child(wrap(
                    div()
                        .text_color(cx.theme().muted_foreground)
                        .child(if pane.rendered.is_none() {
                            "Preparing preview…"
                        } else {
                            "Start writing to see your preview."
                        })
                        .into_any_element(),
                    px(0.),
                    None,
                ));
            }
            return self.preview_panel(body, cx);
        }
        let selected = self
            .writing
            .search
            .as_ref()
            .filter(|s| s.preview)
            .and_then(|s| s.active_block());
        let marks = self
            .writing
            .search
            .as_ref()
            .filter(|s| s.preview)
            .and_then(|s| Some((s.matcher.clone()?, s.active_mark(), s.reveal.clone())));
        let accent = palette::accent(
            self.prefs.scheme == texodus_core::settings::Scheme::Native,
            cx,
        );
        let scroll = pane.scroll.clone();
        let font = themes::font(self.prefs.preview_font, cx);
        let size = px(f32::from(self.prefs.preview_font_size()));
        let leading = self.leading(self.prefs.preview_font_size(), w);
        let grid = self.line_grid();
        // The list borrows ListState mutably while constructing rows.
        // Measure the pane before its child list enters prepaint.
        let viewport = std::rc::Rc::new(std::cell::Cell::new(px(0.)));
        let measure = viewport.clone();
        body = body.child(
            canvas(
                move |bounds, _, _| measure.set(bounds.size.width),
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        );
        let numbers = self.prefs.preview_lines.then(|| self.number_font(cx));
        let blocks = pane.page.clone();
        let render_block = move |i: usize, rows: Option<Rows>, cx: &mut App| {
            let theme = cx.theme();
            let Some(block) = page.model.blocks.get(i) else {
                return div().into_any_element();
            };
            let after = leading * block.after.min(MAX_BLANK) as f32;
            let diagram = page.diagrams.get(&block.id);
            if let Some(Ok(diagram)) = diagram {
                let mut zoom = f32::from(size) / 14.;
                let available = viewport.get();
                let available = available - gutter;
                let inner = f32::from(
                    width.unwrap_or(available).min(available) - column::PREVIEW_SIDE * 2.,
                );
                // Retain legibility for very wide equations and diagrams via horizontal scroll.
                if inner > 0. && diagram.width > 0. {
                    zoom = zoom.min((inner / diagram.width).max(zoom * 0.7));
                }
                return div()
                    .id(SharedString::from(format!("diagram-{}", block.id)))
                    .w_full()
                    .overflow_x_scroll()
                    .py_2()
                    .when(grid, |row| row.pb(px(8.) + after))
                    .when(block.display_math, |row| row.flex())
                    .when(selected == Some(i), |b| b.bg(theme.muted).rounded_md())
                    .child(
                        img(diagram.image.clone())
                            .when(block.display_math, |image| image.mx_auto())
                            .flex_shrink_0()
                            .w(px(diagram.width * zoom))
                            .h(px(diagram.height * zoom)),
                    )
                    .into_any_element();
            }
            let Some(prepared) = page.prepared.get(&block.id) else {
                return div().child("Preparing preview…").into_any_element();
            };
            let tasks = block.tasks.clone();
            let base = block.bytes.start;
            let text = TextView::prepared(
                SharedString::from(format!("md-{}", block.id)),
                prepared
                    .view
                    .get_or_init(|| {
                        Arc::new(PreparedMarkdown::from_ast(
                            (*prepared.ast).clone(),
                            page.theme.as_ref().unwrap(),
                        ))
                    })
                    .clone(),
            )
            .style(gpui_component::text::TextViewStyle {
                table: {
                    let mut style = StyleRefinement::default();
                    if let Node::Root(root) = block.ast.as_ref()
                        && let [Node::Table(t)] = root.children.as_slice()
                        && t.align.len() >= 4
                    {
                        style.overflow.x = Some(Overflow::Scroll);
                    }
                    style
                },
                heading_base_font_size: size,
                highlight_theme: theme.highlight_theme.clone(),
                is_dark: theme.is_dark(),
                source_row: grid.then_some(leading),
                ..Default::default()
            })
            .selectable(true)
            .scrollable(false)
            .marks(marks.clone().map(|(matcher, active, reveal)| {
                let scroll = scroll.clone();
                gpui_component::text::TextMarks {
                    find: Box::new(move |text| matcher.ranges(text)),
                    color: accent.opacity(0.2),
                    active: active
                        .filter(|_| selected == Some(i))
                        .map(|ix| (ix, accent.opacity(0.5))),
                    on_active: Box::new(move |mark, w, cx| {
                        if reveal.take() {
                            let scroll = scroll.clone();
                            w.defer(cx, move |w, _| reveal_mark(mark, &scroll, w));
                        }
                    }),
                }
            }))
            .on_line(rows.map(|rows| {
                std::rc::Rc::new(move |line, row| rows.borrow_mut().push((line, row)))
                    as std::rc::Rc<gpui_component::text::LineHandlerFn>
            }))
            .on_task_toggle(move |local, checked, w, cx| {
                if let Some(task) = tasks.iter().find(|t| t.item == base + local) {
                    windows::task(stamp, task.item, checked, w, cx)
                }
            });
            let (line, gap) = if grid {
                grid_spacing(block, size, leading, after)
            } else {
                (leading / size, px(8.))
            };
            let mut item = div()
                .id(SharedString::from(format!("block-{}", block.id)))
                .when(selected == Some(i), |b| b.bg(theme.muted).rounded_md())
                .font_family(font.clone())
                .text_size(size)
                // Headings scale it with their own font size.
                .line_height(relative(line))
                .w_full()
                .pb(gap)
                .overflow_x_scroll()
                .child(text);
            if let Some(Err(error)) = diagram {
                return item
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(format!(
                                "{} · {error}",
                                if block.display_math {
                                    "LaTeX"
                                } else {
                                    "Mermaid"
                                }
                            )),
                    )
                    .into_any_element();
            }
            let colors = texodus_core::markdown::colors(&block.source);
            if !colors.is_empty() {
                item = item.child(h_flex().flex_wrap().gap_2().py_1().children(
                    colors.into_iter().take(8).map(|color| {
                        h_flex()
                            .gap_1()
                            .text_xs()
                            .child(
                                div()
                                    .size(px(12.))
                                    .rounded_sm()
                                    .bg(rgba(color.rgba))
                                    .border_1()
                                    .border_color(theme.border),
                            )
                            .child(color.literal)
                    }),
                ));
            }
            for extra in &block.extras {
                if let Extra::Note(note) = extra {
                    item = item.child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(note.clone()),
                    );
                }
            }
            item.into_any_element()
        };
        // Keep the entire pane in the list hitbox. Only the contents of
        // individual rows are constrained to the configured reading width.
        let body = body.child(
            list(pane.scroll.clone(), move |i, _, cx| {
                let rows = numbers.is_some().then(Rows::default);
                let block = blocks.model.blocks.get(i);
                let numbers = numbers
                    .clone()
                    .zip(rows.clone())
                    .zip(block)
                    .map(|((font, rows), block)| line_numbers(block, rows, font, leading, gutter));
                let before = block
                    .filter(|_| grid)
                    .map_or(0, |block| block.before.min(MAX_BLANK));
                wrap(render_block(i, rows, cx), leading * before as f32, numbers).into_any_element()
            })
            .pt(column::TOP)
            .pb(px(17.))
            .flex_1()
            .min_h_0()
            .w_full(),
        );
        self.preview_panel(body, cx)
    }
}

const NUMBER_LEFT: Pixels = px(6.);
const NUMBER_RIGHT: Pixels = px(14.);

/// Source lines of a block, counted from 1, and the rows where they start.
type Rows = std::rc::Rc<std::cell::RefCell<Vec<(usize, Bounds<Pixels>)>>>;

/// Most blank rows between two blocks. A block that is too large for the preview can hide
/// thousands of lines.
const MAX_BLANK: usize = 200;

/// Numbers beside a block and the blank lines around it.
fn line_numbers(
    block: &Block,
    rows: Rows,
    (font, size): (Font, Pixels),
    leading: Pixels,
    gutter: Pixels,
) -> AnyElement {
    let first = block.line as isize;
    let (before, count, after) = (block.before, block.rows, block.after);
    canvas(
        |_, _, _| {},
        move |bounds, _, w, cx| {
            let line = f32::from(leading);
            let (top, bottom) = (f32::from(bounds.top()), f32::from(bounds.bottom()));
            let mut known = rows
                .take()
                .into_iter()
                .map(|(line, row)| (line as isize, f32::from(row.center().y)))
                .collect::<Vec<_>>();
            if known.is_empty() {
                // A picture, a formula or a rule has no text rows.
                let start = top + line * (before.min(MAX_BLANK) as f32 + 0.5);
                let end = bottom - line * (after.min(MAX_BLANK) as f32 + 0.5);
                let step = (end - start).max(0.) / count.saturating_sub(1).max(1) as f32;
                let step = step.max(f32::from(size) * NUMBER_STEP);
                known.extend(
                    (0..count)
                        .map(|ix| (ix as isize + 1, start + step * ix as f32))
                        .take_while(|(ix, y)| *ix == 1 || *y <= end + 1.),
                );
            }
            let lines = 1 - before as isize..(count + after) as isize + 1;
            let color = cx.theme().muted_foreground;
            let visible = w.content_mask().bounds;
            for (line, center) in place_numbers(
                &known,
                lines,
                (top, bottom),
                line,
                f32::from(size) * NUMBER_STEP,
            ) {
                let y = px(center) - leading / 2.;
                if y + leading < visible.top() || y > visible.bottom() {
                    continue;
                }
                let text = SharedString::from((first + line).to_string());
                let run = TextRun {
                    len: text.len(),
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let number = w.text_system().shape_line(text, size, &[run], None);
                let origin = point(bounds.right() - number.width, y);
                #[cfg(feature = "smoke")]
                cx.default_global::<super::smoke::PreviewLines>()
                    .0
                    .insert((first + line) as usize, origin.y);
                _ = number.paint(origin, leading, TextAlign::Left, None, w, cx);
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    // The text starts after the gutter and the margin.
    .w(gutter + column::PREVIEW_SIDE - NUMBER_RIGHT)
    .h_full()
    .into_any_element()
}

/// Smallest distance between two numbers, relative to their font size.
const NUMBER_STEP: f32 = 0.8;

/// Vertical centers of line numbers. Lines without text go directly above the next known one,
/// or are spread evenly where their markup takes less room than in the source. Numbers that
/// would overlap are left out.
fn place_numbers(
    known: &[(isize, f32)],
    lines: std::ops::Range<isize>,
    (top, bottom): (f32, f32),
    leading: f32,
    step: f32,
) -> Vec<(isize, f32)> {
    let mut placed = vec![];
    let mut last = (lines.start - 1, top - leading / 2.);
    let end = (lines.end, bottom + leading / 2.);
    for &next in known.iter().chain([&end]) {
        let missing = next.0 - last.0;
        if missing > 1 {
            let distance = leading.min((next.1 - last.1) / missing as f32);
            let mut previous = last.1;
            for line in last.0 + 1..next.0 {
                let y = next.1 - distance * (next.0 - line) as f32;
                if y - previous >= step && next.1 - y >= step {
                    placed.push((line, y));
                    previous = y;
                }
            }
        }
        if next.0 < lines.end {
            placed.push(next);
        }
        last = next;
    }
    placed
}

/// Line height of a block, relative to its font, and the space under it. A heading is larger
/// than its source line, so it gets tighter lines and takes some room from the blank ones.
fn grid_spacing(block: &Block, size: Pixels, leading: Pixels, after: Pixels) -> (f32, Pixels) {
    const HEADING_LINE: f32 = 1.25;
    if let Node::Root(root) = block.ast.as_ref()
        && let [Node::Heading(heading)] = root.children.as_slice()
    {
        // Sizes and the bottom padding of headings in TextView.
        let scale = match heading.depth {
            1 => 2.,
            2 => 1.5,
            3 => 1.25,
            4 => 1.125,
            _ => 1.,
        };
        let height = size * scale * HEADING_LINE + px(4.8);
        let rows = leading * block.rows as f32 + after;
        return (HEADING_LINE, (rows - height).max(px(0.)));
    }
    (leading / size, after)
}

/// Scroll so that the search bar and the pane edges do not cover a match.
fn reveal_mark(mark: Bounds<Pixels>, scroll: &ListState, w: &mut Window) {
    let view = scroll.viewport_bounds();
    let top = view.top() + px(100.).min(view.size.height / 3.);
    if mark.top() < top || mark.bottom() > view.bottom() - px(20.) {
        scroll.scroll_by(mark.top() - top);
        w.refresh();
    }
}

fn preview_text(model: &Preview) -> String {
    let mut text = String::with_capacity(model.source_bytes);
    for block in &model.blocks {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&block.text);
    }
    text
}

pub(super) fn copy_preview(text: String, cx: &mut App) {
    if text.is_empty() {
        return;
    }
    #[cfg(feature = "smoke")]
    if cx.global::<windows::Windows>().smoke {
        cx.set_global(super::smoke::PreviewCopy(text));
        return;
    }
    cx.write_to_clipboard(ClipboardItem::new_string(text));
}

#[cfg(test)]
mod tests {
    use super::place_numbers;

    #[test]
    fn hidden_lines_are_numbered_beside_the_text() {
        // A fenced block: fences around two rows of code, two blank lines after it.
        let rows = place_numbers(&[(2, 36.), (3, 60.)], 1..7, (0., 144.), 24., 12.);
        assert_eq!(
            rows,
            [(1, 12.), (2, 36.), (3, 60.), (4, 84.), (5, 108.), (6, 132.)]
        );
        // Two lines before the first block, then a wrapped line above a blank one.
        let rows = place_numbers(&[(1, 60.), (3, 156.)], -1..4, (0., 168.), 24., 12.);
        assert_eq!(rows, [(-1, 12.), (0, 36.), (1, 60.), (2, 132.), (3, 156.)]);
    }
    #[test]
    fn crowded_numbers_do_not_overlap() {
        // The separator of a table has no row of its own.
        let rows = place_numbers(&[(1, 16.), (3, 49.)], 1..4, (0., 66.), 24., 12.);
        assert_eq!(rows, [(1, 16.), (2, 32.5), (3, 49.)]);
        let rows = place_numbers(&[(1, 12.), (900, 60.)], 1..901, (0., 72.), 24., 12.);
        assert_eq!(rows.first(), Some(&(1, 12.)));
        assert_eq!(rows.last(), Some(&(900, 60.)));
        assert!(rows.windows(2).all(|pair| pair[1].1 - pair[0].1 >= 12.));
    }
}
