use super::*;
use gpui_component::input;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Action)]
#[action(namespace=texodus,no_json)]
pub(super) struct Command(pub Op);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Focus,
    Palette,
    Scheme(texodus_core::settings::Scheme),
    About,
    #[cfg(target_os = "macos")]
    CheckUpdates,
    Preferences,
    Reopen,
    Pin,
    PinId(Id),
    MoveLeft,
    MoveRight,
    NewWindow,
    QuickOpen,
    New,
    Open,
    OpenFolder,
    Sidebar,
    Workspace,
    Outline,
    Save,
    SaveAs,
    Export(exporting::Format),
    AutoSave,
    Restore,
    Reload,
    Close,
    Quit,
    Find,
    FindInProject,
    Replace,
    Format(texodus_core::markdown::Format),
    FindNext,
    FindPrevious,
    Bold,
    Italic,
    Code,
    Editor,
    Split,
    Preview,
    Sync,
    Light,
    Dark,
    System,
    Larger,
    Smaller,
    Next,
    Previous,
}
pub(super) fn bind(cx: &mut App) {
    use Op::*;
    let key = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    cx.bind_keys([
        KeyBinding::new(
            &format!("{key}-a"),
            input::SelectAll,
            Some("TexodusPreview"),
        ),
        KeyBinding::new(&format!("{key}-c"), input::Copy, Some("TexodusPreview")),
        KeyBinding::new("escape", input::Escape, Some("TexodusPreview")),
        KeyBinding::new(&format!("{key}-z"), gpui_component::input::Undo, None),
        KeyBinding::new(&format!("{key}-shift-z"), gpui_component::input::Redo, None),
    ]);
    for (suffix, op) in [
        ("shift-f", Focus),
        ("k", Palette),
        (",", Preferences),
        ("shift-t", Reopen),
        ("shift-p", Pin),
        ("alt-shift-left", MoveLeft),
        ("alt-shift-right", MoveRight),
        ("n", New),
        ("shift-n", NewWindow),
        ("p", QuickOpen),
        ("o", Open),
        ("shift-o", OpenFolder),
        ("alt-s", Sidebar),
        ("s", Save),
        ("shift-s", SaveAs),
        ("w", Close),
        ("q", Quit),
        ("f", Find),
        ("alt-f", Replace),
        ("alt-shift-f", FindInProject),
        ("g", FindNext),
        ("shift-g", FindPrevious),
        ("b", Bold),
        ("i", Italic),
        ("e", Code),
        ("1", Editor),
        ("2", Split),
        ("3", Preview),
        ("=", Larger),
        ("-", Smaller),
        ("alt-right", Next),
        ("alt-left", Previous),
    ] {
        cx.bind_keys([KeyBinding::new(
            &format!("{key}-{suffix}"),
            Command(op),
            None,
        )]);
    }
    use texodus_core::markdown::Format as F;
    for (suffix, format) in [
        ("u", F::Underline),
        ("shift-x", F::Strike),
        ("alt-e", F::CodeBlock),
        ("alt-k", F::Link),
        ("alt-shift-k", F::Image),
        ("alt-t", F::Table),
        ("alt-c", F::Toc),
        ("alt-r", F::Rule),
        ("shift-8", F::Bullet),
        ("shift-7", F::Ordered),
        ("shift-9", F::Task),
        ("alt-q", F::Quote),
        ("alt-0", F::Paragraph),
        ("alt-1", F::Heading(1)),
        ("alt-2", F::Heading(2)),
        ("alt-3", F::Heading(3)),
        ("alt-4", F::Heading(4)),
        ("alt-5", F::Heading(5)),
        ("alt-6", F::Heading(6)),
    ] {
        cx.bind_keys([KeyBinding::new(
            &format!("{key}-{suffix}"),
            Command(Op::Format(format)),
            None,
        )]);
    }
}
pub(super) fn install(prefs: Settings, cx: &mut App) {
    cx.set_menus(menus(prefs));
}

pub(super) fn menus(prefs: Settings) -> [Menu; 5] {
    use Op::*;
    let action = |name: &'static str, op| MenuItem::action(name, Command(op));
    let mut application = vec![action("About Texodus", About)];
    #[cfg(target_os = "macos")]
    if updater::ready() {
        application.push(action("Check for Updates…", CheckUpdates));
    }
    application.extend([
        MenuItem::separator(),
        action("Settings…", Preferences),
        MenuItem::separator(),
        action("Quit Texodus", Quit),
    ]);
    [
        Menu::new(NAME).items(application),
        Menu::new("File").items([
            action("New", New),
            action("New Window", NewWindow),
            action("Quick Open…", QuickOpen),
            action("Open…", Open),
            action("Open Folder…", OpenFolder),
            MenuItem::separator(),
            action("Save", Save),
            action("Save As…", SaveAs),
            action("Export HTML…", Export(exporting::Format::Html)),
            action("Export PDF…", Export(exporting::Format::Pdf)),
            action("Export TXT…", Export(exporting::Format::Txt)),
            action("Auto Save", AutoSave).checked(prefs.auto_save),
            action("Restore Tabs on Launch", Restore).checked(prefs.restore_session),
            MenuItem::separator(),
            action("Pin or Unpin Tab", Pin),
            action("Move Tab Left", MoveLeft),
            action("Move Tab Right", MoveRight),
            action("Reopen Closed Tab", Reopen),
            action("Close Tab", Close),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", input::Undo, OsAction::Undo),
            MenuItem::os_action("Redo", input::Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", input::Cut, OsAction::Cut),
            MenuItem::os_action("Copy", input::Copy, OsAction::Copy),
            MenuItem::os_action("Paste", input::Paste, OsAction::Paste),
            MenuItem::os_action("Select All", input::SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            action("Find", Find),
            action("Find and Replace…", Replace),
            action("Find Next", FindNext),
            action("Find Previous", FindPrevious),
            action("Find in Project…", FindInProject),
        ]),
        Menu::new("Format").items(format_items()),
        Menu::new("View").items([
            action("Command Palette…", Palette),
            action("Toggle Focus Mode", Focus),
            MenuItem::separator(),
            action("Show Sidebar", Sidebar).checked(prefs.sidebar),
            action("Show Workspace", Workspace).checked(prefs.show_workspace),
            action("Show Outline", Outline).checked(prefs.show_outline),
            MenuItem::separator(),
            action("Editor Only", Editor),
            action("Split", Split),
            action("Preview Only", Preview),
            action("Toggle Scroll Sync", Sync),
            MenuItem::separator(),
            action("Larger Text", Larger),
            action("Smaller Text", Smaller),
            MenuItem::separator(),
            action("System Theme", System),
            action("Light Theme", Light),
            action("Dark Theme", Dark),
            MenuItem::separator(),
            action("Next Tab", Next),
            action("Previous Tab", Previous),
        ]),
    ]
}

pub(super) fn formats() -> Vec<(&'static str, texodus_core::markdown::Format)> {
    use texodus_core::markdown::Format::*;
    vec![
        ("Bold", Bold),
        ("Italic", Italic),
        ("Underline", Underline),
        ("Strikethrough", Strike),
        ("Inline Code", Code),
        ("Code Block", CodeBlock),
        ("Heading 1", Heading(1)),
        ("Heading 2", Heading(2)),
        ("Heading 3", Heading(3)),
        ("Heading 4", Heading(4)),
        ("Heading 5", Heading(5)),
        ("Heading 6", Heading(6)),
        ("Paragraph", Paragraph),
        ("Bullet List", Bullet),
        ("Numbered List", Ordered),
        ("Task List", Task),
        ("Blockquote", Quote),
        ("Link", Link),
        ("Image", Image),
        ("Table", Table),
        ("Horizontal Rule", Rule),
        ("Table of Contents", Toc),
        ("Indent", Indent),
        ("Outdent", Outdent),
    ]
}
fn format_items() -> Vec<MenuItem> {
    formats()
        .into_iter()
        .map(|(name, format)| MenuItem::action(name, Command(format_op(format))))
        .collect()
}

pub(super) fn format_op(f: texodus_core::markdown::Format) -> Op {
    use texodus_core::markdown::Format as F;
    match f {
        F::Bold => Op::Bold,
        F::Italic => Op::Italic,
        F::Code => Op::Code,
        _ => Op::Format(f),
    }
}
