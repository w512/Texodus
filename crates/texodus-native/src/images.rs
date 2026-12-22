//! Pasted and dropped images. Files are written beside the document in the background,
//! then linked at the cursor as one undoable edit.
use super::*;
use std::{io::Cursor, path::Path};
use texodus_core::{assets, markdown::Edit};

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Source {
    Data(Vec<u8>),
    File(PathBuf),
}

/// Images to insert instead of the usual text. Text wins, because office apps also
/// offer a picture of the copied text.
fn from_clipboard(item: ClipboardItem) -> Option<Vec<Source>> {
    let mut images = vec![];
    let mut text = false;
    for entry in item.into_entries() {
        match entry {
            ClipboardEntry::ExternalPaths(paths) => {
                return (!paths.paths().is_empty()
                    && paths.paths().iter().all(|p| assets::is_image(p)))
                .then(|| paths.paths().iter().cloned().map(Source::File).collect());
            }
            ClipboardEntry::Image(image) => images.push(Source::Data(image.bytes)),
            ClipboardEntry::String(s) => text |= !s.text().trim().is_empty(),
        }
    }
    (!text && !images.is_empty()).then_some(images)
}
fn clipboard(cx: &App) -> Option<ClipboardItem> {
    #[cfg(feature = "smoke")]
    if let Some(item) = cx.try_global::<smoke::TestClipboard>() {
        return Some(item.0.clone());
    }
    cx.read_from_clipboard()
}
/// Keep formats that Markdown readers display and convert the others to PNG.
fn encode(bytes: Vec<u8>) -> Result<(Vec<u8>, &'static str), String> {
    use image::ImageFormat::*;
    let Ok(format) = image::guess_format(&bytes) else {
        return svg::local(&bytes)
            .map(|_| (bytes, "svg"))
            .map_err(|_| "Unsupported image format".into());
    };
    let extension = match format {
        Png => "png",
        Jpeg => "jpg",
        Gif => "gif",
        _ => {
            let image =
                image::load_from_memory_with_format(&bytes, format).map_err(|e| e.to_string())?;
            let mut png = Cursor::new(Vec::new());
            image.write_to(&mut png, Png).map_err(|e| e.to_string())?;
            return Ok((png.into_inner(), "png"));
        }
    };
    Ok((bytes, extension))
}
/// Returns the default description and the URL.
fn store(document: &Path, folder: &str, source: Source) -> Result<(String, String), String> {
    let (bytes, stem) = match source {
        Source::Data(bytes) => (bytes, None),
        Source::File(path) => {
            let size = path.metadata().map_err(|e| e.to_string())?.len();
            if size > texodus_core::preview::MAX_BYTES {
                return Err("The image is larger than 20 MiB".into());
            }
            let stem = path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
            (bytes, Some((stem, path)))
        }
    };
    let original = bytes.len();
    let (bytes, extension) = encode(bytes)?;
    if bytes.len() as u64 > texodus_core::preview::MAX_BYTES {
        return Err("The image is larger than 20 MiB".into());
    }
    let Some((stem, path)) = stem else {
        let url = assets::store(document, folder, "image", extension, &bytes);
        return Ok((String::new(), url.map_err(|e| e.to_string())?));
    };
    // An image that is already part of the project needs no copy, unless it was converted.
    if bytes.len() == original
        && let Some(url) = assets::nearby(document, &path)
    {
        return Ok((stem, url));
    }
    let url = assets::store(document, folder, &stem, extension, &bytes);
    Ok((stem, url.map_err(|e| e.to_string())?))
}

impl Desk {
    /// Returns false if the clipboard should be pasted as text.
    pub(super) fn paste_images(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let input = self.tabs.current().view.input.clone();
        if !input.focus_handle(cx).is_focused(w)
            || input.update(cx, |s, cx| s.marked_text_range(w, cx).is_some())
        {
            return false;
        }
        let Some(images) = clipboard(cx).and_then(from_clipboard) else {
            return false;
        };
        self.add_images(images, w, cx);
        true
    }
    pub(super) fn drop_files(&mut self, paths: &[PathBuf], w: &mut Window, cx: &mut Context<Self>) {
        let (images, documents): (Vec<_>, Vec<_>) = paths
            .iter()
            .cloned()
            .partition(|p| assets::is_image(p) && !p.is_dir());
        if !images.is_empty() {
            let position = w.mouse_position();
            if self.effective_layout() != Layout::Preview
                && self
                    .writing
                    .editor_bounds
                    .is_some_and(|b| b.contains(&position))
            {
                self.tabs.current().view.input.update(cx, |s, cx| {
                    let at = s.index_for_mouse_position(position);
                    s.set_selection(at..at, w, cx)
                });
            }
            self.add_images(images.into_iter().map(Source::File).collect(), w, cx);
        }
        if !documents.is_empty() {
            self.open_many(documents, w, cx);
        }
    }
    pub(super) fn add_images(
        &mut self,
        images: Vec<Source>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.effective_layout() == Layout::Preview {
            self.message = Some("Switch to the editor or split view to add images".into());
            cx.notify();
            return;
        }
        let doc = self.tabs.current();
        let id = doc.stamp.id;
        let Some(document) = doc.disk.as_ref().map(|d| d.path.clone()) else {
            // Links are relative, so the document needs a place first.
            if self.begin(cx) {
                self.pending_images = images;
                self.message = Some("Save the document to add the image beside it".into());
                self.choose(id, true, operations::After::Stay, w, cx);
            }
            return;
        };
        if !self.begin(cx) {
            return;
        }
        let folder = self.prefs.image_folder;
        cx.spawn_in(w, async move |this, cx| {
            let (links, error) = cx
                .background_executor()
                .spawn(async move {
                    let mut links = vec![];
                    for image in images {
                        match store(&document, folder.as_str(), image) {
                            Ok(link) => links.push(link),
                            Err(e) => return (links, Some(format!("Image not added · {e}"))),
                        }
                    }
                    (links, None)
                })
                .await;
            _ = this.update_in(cx, |d, w, cx| {
                d.end(error, cx);
                d.link_images(id, links, w, cx);
            });
        })
        .detach();
    }
    fn link_images(
        &mut self,
        id: Id,
        mut links: Vec<(String, String)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.tabs.get(id) else {
            return;
        };
        if links.is_empty() {
            return;
        }
        let input = doc.view.input.clone();
        input.update(cx, |s, cx| {
            let mut range = s.selected_range();
            let selected = s.selected_value();
            if selected.contains('\n') {
                // Do not replace whole paragraphs with an image.
                range = range.end..range.end;
            } else if !selected.trim().is_empty() {
                links[0].0 = selected.trim().to_string();
            }
            let text = links
                .iter()
                .map(|(alt, url)| assets::markdown(alt, url))
                .collect::<Vec<_>>()
                .join("\n");
            let end = range.start + text.len();
            let edit = Edit {
                range,
                text,
                selection: end..end,
            };
            s.replace_transaction(edit.range, &edit.text, edit.selection, w, cx);
        });
        if id != self.tabs.active {
            self.document_focus(cx).focus(w, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Source, encode, from_clipboard, store};
    use gpui::{ClipboardEntry, ClipboardItem, ClipboardString, ExternalPaths};
    use std::{fs, io::Cursor, path::PathBuf};

    fn picture(format: image::ImageFormat) -> Vec<u8> {
        let mut bytes = Cursor::new(vec![]);
        image::RgbImage::from_pixel(2, 3, image::Rgb([200, 10, 10]))
            .write_to(&mut bytes, format)
            .unwrap();
        bytes.into_inner()
    }
    #[test]
    fn clipboard_text_and_other_files_paste_as_usual() {
        let image = || {
            ClipboardEntry::Image(gpui::Image::from_bytes(
                gpui::ImageFormat::Png,
                picture(image::ImageFormat::Png),
            ))
        };
        let text = |s: &str| ClipboardEntry::String(ClipboardString::new(s.into()));
        let files = |names: &[&str]| {
            ClipboardEntry::ExternalPaths(ExternalPaths(names.iter().map(PathBuf::from).collect()))
        };
        let read = |entries| from_clipboard(ClipboardItem { entries });
        assert_eq!(read(vec![image()]).unwrap().len(), 1);
        assert!(read(vec![image(), text("cells")]).is_none());
        assert!(read(vec![text("only text")]).is_none());
        // Finder adds file names as text.
        assert_eq!(
            read(vec![files(&["/a.PNG", "/b.jpg"]), text("a.PNG")]).unwrap(),
            [Source::File("/a.PNG".into()), Source::File("/b.jpg".into())]
        );
        assert!(read(vec![files(&["/a.png", "/b.txt"]), text("a.png")]).is_none());
    }
    #[test]
    fn stores_common_formats_and_converts_the_rest() {
        use image::ImageFormat::*;
        for (format, extension) in [(Png, "png"), (Jpeg, "jpg")] {
            let bytes = picture(format);
            assert_eq!(encode(bytes.clone()).unwrap(), (bytes, extension));
        }
        for format in [Bmp, Tiff, WebP] {
            let (bytes, extension) = encode(picture(format)).unwrap();
            assert_eq!(extension, "png");
            let image = image::load_from_memory_with_format(&bytes, Png).unwrap();
            assert_eq!((image.width(), image.height()), (2, 3));
        }
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4"/></svg>"#;
        assert_eq!(encode(svg.to_vec()).unwrap().1, "svg");
        assert!(encode(b"plain text".to_vec()).is_err());
    }
    #[test]
    fn copies_outside_images_and_links_project_ones() {
        let root = std::env::temp_dir().join(format!("texodus-images-{}", std::process::id()));
        let notes = root.join("notes");
        fs::create_dir_all(notes.join("media")).unwrap();
        let document = notes.join("note.md");
        fs::write(&document, "").unwrap();
        let bytes = picture(image::ImageFormat::Png);
        let (inside, outside) = (notes.join("media/a b.png"), root.join("Снимок 1.png"));
        fs::write(&inside, &bytes).unwrap();
        fs::write(&outside, &bytes).unwrap();
        let add = |source| store(&document, "assets", source).unwrap();
        assert_eq!(
            add(Source::File(inside)),
            ("a b".into(), "media/a%20b.png".into())
        );
        assert!(!notes.join("assets").exists());
        assert_eq!(
            add(Source::File(outside.clone())),
            ("Снимок 1".into(), "assets/Снимок-1.png".into())
        );
        assert_eq!(add(Source::Data(bytes)).1, "assets/image.png");
        assert!(outside.exists());
        fs::write(&outside, "not an image").unwrap();
        assert!(store(&document, "assets", Source::File(outside)).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
