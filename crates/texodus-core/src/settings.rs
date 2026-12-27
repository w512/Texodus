use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Layout {
    Editor,
    Split,
    Preview,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Theme {
    Light,
    Dark,
    System,
}
#[derive(Clone, Copy, Serialize, Deserialize, Debug, Default, PartialEq, Eq)]
pub enum Scheme {
    #[default]
    Native,
    Default,
    Solarized,
    Nord,
    Monokai,
    Dracula,
    GitHub,
    Catppuccin,
    Gruvbox,
    Everforest,
    Matrix,
    KitAyu,
    KitCatppuccin,
    KitEverforest,
    KitFlexoki,
    KitGruvbox,
    KitHybrid,
    KitMac,
    KitMellifluous,
    KitMolokai,
    KitSolarized,
}
#[derive(Clone, Copy, Serialize, Deserialize, Debug, Default, PartialEq, Eq)]
pub enum Typeface {
    #[default]
    Mono,
    System,
    Serif,
    Courier,
}
/// The name of a single folder that is valid on every supported system.
/// Stored inline, so that settings stay `Copy`.
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(try_from = "String", into = "String")]
pub struct FolderName {
    bytes: [u8; Self::MAX],
    len: u8,
}
impl FolderName {
    const MAX: usize = 120;
    pub fn new(name: &str) -> Option<Self> {
        let name = name.trim();
        if name.is_empty()
            || name.len() > Self::MAX
            || name.ends_with('.')
            || name.contains(|c: char| c.is_control() || r#"/\:*?"<>|"#.contains(c))
        {
            return None;
        }
        let mut bytes = [0; Self::MAX];
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        Some(Self {
            bytes,
            len: name.len() as u8,
        })
    }
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or_default()
    }
}
impl Default for FolderName {
    fn default() -> Self {
        Self::new("assets").unwrap()
    }
}
impl std::fmt::Debug for FolderName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.as_str().fmt(f)
    }
}
impl TryFrom<String> for FolderName {
    type Error = &'static str;
    fn try_from(name: String) -> Result<Self, Self::Error> {
        Self::new(&name).ok_or("Expected a folder name")
    }
}
impl From<FolderName> for String {
    fn from(name: FolderName) -> Self {
        name.as_str().into()
    }
}
#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    pub layout: Layout,
    pub theme: Theme,
    pub size: u8,
    pub scheme: Scheme,
    pub editor_font: Typeface,
    pub preview_font: Typeface,
    pub line_height: u8,
    pub document_width: u16,
    /// Independent preview size, retained while the editor and preview are linked.
    pub preview_size: u8,
    pub sync_font_size: bool,
    /// Number the source lines in the preview.
    pub preview_lines: bool,
    pub smart_typing: bool,
    pub sync: bool,
    pub sidebar: bool,
    pub sidebar_width: u16,
    pub show_workspace: bool,
    pub show_outline: bool,
    /// Workspace share of the combined section height, in thousandths.
    pub workspace_share: u16,
    pub auto_save: bool,
    pub restore_session: bool,
    /// Folder beside the document for pasted and dropped images.
    pub image_folder: FolderName,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            layout: Layout::Split,
            theme: Theme::System,
            size: 15,
            scheme: Scheme::Native,
            editor_font: Typeface::Mono,
            preview_font: Typeface::System,
            line_height: 160,
            document_width: 0,
            preview_size: 15,
            sync_font_size: true,
            preview_lines: false,
            smart_typing: true,
            sync: true,
            sidebar: false,
            sidebar_width: 203,
            show_workspace: true,
            show_outline: true,
            workspace_share: 500,
            auto_save: false,
            restore_session: true,
            image_folder: FolderName::default(),
        }
    }
}
impl Settings {
    pub const SIDEBAR_MIN: u16 = 160;
    pub const SIDEBAR_MAX: u16 = 600;

    pub fn preview_font_size(&self) -> u8 {
        if self.sync_font_size {
            self.size
        } else {
            self.preview_size
        }
    }

    pub fn adjust_editor_size(&mut self, delta: i16) {
        self.size = i16::from(self.size).saturating_add(delta).clamp(11, 32) as u8;
    }

    pub fn adjust_preview_size(&mut self, delta: i16) {
        if self.sync_font_size {
            self.adjust_editor_size(delta);
        } else {
            self.preview_size = i16::from(self.preview_size)
                .saturating_add(delta)
                .clamp(11, 32) as u8;
        }
    }

    /// Read what is usable. Each unrecognized value falls back to its own default,
    /// and its name is returned.
    fn parse(bytes: &[u8]) -> io::Result<(Self, Vec<String>)> {
        let mut json: serde_json::Value =
            serde_json::from_slice(bytes).map_err(io::Error::other)?;
        // Serde would also accept an array of fields.
        if !json.is_object() {
            return Err(io::Error::other("Expected a JSON object"));
        }
        // Before font sizes were linked, 100% meant 14 logical pixels.
        if json.get("preview_size").is_none()
            && let Some(zoom) = json.get("preview_zoom").and_then(|v| v.as_u64())
        {
            json["preview_size"] = ((zoom.clamp(75, 200) * 14 + 50) / 100).into();
        }
        if let Ok(settings) = Self::deserialize(&json) {
            return Ok((settings, vec![]));
        }
        let mut settings = Self::default();
        let mut known = serde_json::Map::new();
        let mut rejected = vec![];
        for (name, value) in json.as_object().into_iter().flatten() {
            known.insert(name.clone(), value.clone());
            match Self::deserialize(serde_json::Value::Object(known.clone())) {
                Ok(s) => settings = s,
                Err(_) => {
                    known.remove(name);
                    rejected.push(name.clone());
                }
            }
        }
        Ok((settings, rejected))
    }

    /// Copy a settings file that cannot be read in full before it is overwritten.
    pub fn preserve_unreadable(path: &Path) -> io::Result<Option<PathBuf>> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        if Self::parse(&bytes).is_ok_and(|(_, rejected)| rejected.is_empty()) {
            return Ok(None);
        }
        let mut copy = tempfile::Builder::new()
            .prefix("damaged-settings-")
            .suffix(".json")
            .tempfile_in(
                path.parent()
                    .ok_or_else(|| io::Error::other("Missing settings directory"))?,
            )?;
        copy.write_all(&bytes)?;
        copy.as_file().sync_all()?;
        let (_, copy) = copy.keep().map_err(|e| e.error)?;
        Ok(Some(copy))
    }

    pub fn load(path: &Path) -> (Self, Option<String>) {
        match fs::read(path).and_then(|bytes| Self::parse(&bytes)) {
            Ok((mut s, rejected)) => {
                s.sidebar_width = s.sidebar_width.clamp(Self::SIDEBAR_MIN, Self::SIDEBAR_MAX);
                s.workspace_share = s.workspace_share.clamp(1, 999);
                if !s.show_workspace && !s.show_outline {
                    s.sidebar = false;
                }
                s.size = s.size.clamp(11, 32);
                s.line_height = s.line_height.clamp(110, 220);
                s.preview_size = s.preview_size.clamp(11, 32);
                if s.document_width != 0 {
                    s.document_width = s.document_width.clamp(360, 1600);
                }
                let warning = (!rejected.is_empty()).then(|| {
                    format!(
                        "Using defaults for unrecognized settings: {}",
                        rejected.join(", ")
                    )
                });
                (s, warning)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (Self::default(), None),
            Err(e) => (
                Self::default(),
                Some(format!("Using default settings: {e}")),
            ),
        }
    }
    pub fn store(self, path: &Path) -> io::Result<()> {
        store_json(&self, path)
    }
}
pub(crate) fn store_json(value: &impl Serialize, path: &Path) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing settings directory"))?;
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(&serde_json::to_vec_pretty(value)?)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}
