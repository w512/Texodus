use std::{fs, path::Path};
use tempfile::tempdir;
use texodus_core::{Tabs, files::*, preview::*, settings::*, text::*};

fn loaded() -> Loaded {
    Loaded {
        disk: Disk {
            path: "a.md".into(),
            hash: hash("A"),
            format: Format::default(),
        },
        text: "A".into(),
    }
}
#[test]
fn format_roundtrip() {
    for text in ["", "hello", "hi\n\n", "Б👩‍💻\nа"] {
        for bom in [false, true] {
            for crlf in [false, true] {
                let f = Format { bom, crlf };
                let bytes = f.encode(text);
                let (g, s) = Format::decode(&bytes).unwrap();
                assert_eq!(text, s);
                assert_eq!(g.encode(&s), bytes)
            }
        }
    }
    assert!(Format::decode(&[0x80]).is_err());
    let (f, s) = Format::decode(b"a\r\nb\nc\r").unwrap();
    assert_eq!(f.encode(&s), b"a\r\nb\r\nc\r\n");
}
#[test]
fn dirty_undo_redo_and_revisions() {
    let mut t = Tabs::new(());
    t.loaded(t.current().stamp, loaded(), None, |_| ());
    assert_eq!(t.docs.len(), 1);
    let stamp = t.current().stamp;
    for (text, dirty) in [("AB", true), ("A", false), ("AB", true)] {
        t.get_mut(stamp.id).unwrap().change(text);
        assert_eq!(t.current().dirty(), dirty);
        assert!(!t.valid(stamp))
    }
}
#[test]
fn delayed_save_after_switch_and_edit() {
    let mut t = Tabs::new(());
    let id = t.active;
    t.get_mut(id).unwrap().change("A");
    let s = t.current().stamp;
    t.get_mut(id).unwrap().change("B");
    t.blank(());
    assert!(!t.saved(s, "A", loaded().disk));
    assert!(t.get(id).unwrap().dirty());
    assert!(!t.current().dirty());
    t.get_mut(id).unwrap().change("A");
    assert!(!t.get(id).unwrap().dirty());
    t.close(id, || ());
    assert!(!t.saved(s, "A", loaded().disk));
    assert!(!t.valid(s));
}
#[test]
fn delayed_read_cannot_replace_newer_tab() {
    for close in [true, false] {
        let mut t = Tabs::new(1);
        let s = t.current().stamp;
        t.blank(2);
        if close {
            t.close(s.id, || 0)
        }
        t.loaded(s, loaded(), None, |_| 3);
        assert_eq!(t.current().view, 2);
        assert_eq!(t.docs.last().unwrap().view, 3);
        let existing = t.docs.last().unwrap().stamp.id;
        t.loaded(t.current().stamp, loaded(), Some(existing), |_| panic!());
        assert_eq!(t.active, existing);
        while t.docs.len() > 1 {
            t.close(t.active, || 0)
        }
        let old = t.active;
        t.close(old, || 9);
        assert_ne!(old, t.active);
        assert_eq!(t.current().view, 9)
    }
}
#[test]
fn invalid_read_is_not_a_write() {
    let dir = tempdir().unwrap();
    let p = dir.path().join("bad.md");
    fs::write(&p, [0xff, 0xff]).unwrap();
    assert!(open(&p).is_err());
    assert_eq!(fs::read(p).unwrap(), [0xff, 0xff])
}
#[test]
fn conflicts_delete_save_as_and_occupied() {
    let dir = tempdir().unwrap();
    let p = dir.path().join("Мой файл.md");
    let mut t = Tabs::new(());
    let (_, mut req) = t.prepare(t.active, "A".into(), Some(p.clone())).unwrap();
    let Outcome::Written(d) = req.save().unwrap() else {
        panic!()
    };
    assert!(matches!(req.save(), Ok(Outcome::Conflict { .. })));
    req.path = d.path.clone();
    req.expected = Some(d.hash);
    fs::write(&p, "B").unwrap();
    let Outcome::Conflict { actual, .. } = req.save().unwrap() else {
        panic!()
    };
    assert_eq!(fs::read(&p).unwrap(), b"B");
    req.expected = actual;
    fs::write(&p, "C").unwrap();
    assert!(matches!(req.save(), Ok(Outcome::Conflict { .. })));
    fs::remove_file(&p).unwrap();
    assert!(matches!(
        req.save(),
        Ok(Outcome::Conflict { actual: None, .. })
    ));
    req.expected = None;
    assert!(matches!(req.save(), Ok(Outcome::Written(_))));
    t.loaded(t.current().stamp, open(&p).unwrap(), None, |_| ());
    t.blank(());
    let (_, other) = t.prepare(t.active, "B".into(), Some(p.clone())).unwrap();
    assert!(other.save().is_err());
    assert_eq!(fs::read(&p).unwrap(), b"A");
}
#[cfg(unix)]
#[test]
fn aliases_and_permissions() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempdir().unwrap();
    let p = dir.path().join("тест.md");
    let alias = dir.path().join("alias");
    fs::write(&p, "old").unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o640)).unwrap();
    symlink(&p, &alias).unwrap();
    let d = open(&alias).unwrap().disk;
    assert!(same(&d.path, &p));
    let hard = dir.path().join("hard");
    fs::hard_link(&p, &hard).unwrap();
    assert!(same(&hard, &alias));
    let req = WriteRequest {
        path: d.path,
        expected: Some(d.hash),
        text: "new".into(),
        format: d.format,
        occupied: vec![],
    };
    assert!(matches!(req.save(), Ok(Outcome::Written(_))));
    assert!(alias.is_symlink());
    assert_eq!(fs::read(&alias).unwrap(), b"new");
    assert_eq!(p.metadata().unwrap().permissions().mode() & 0o777, 0o640);
}
#[cfg(unix)]
#[test]
fn new_files_get_usual_permissions_and_existing_ones_keep_theirs() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let usual = root.join("usual.md");
    fs::write(&usual, "").unwrap();
    let mut req = WriteRequest {
        path: root.join("new.md"),
        expected: None,
        text: "one".into(),
        format: Format::default(),
        occupied: vec![],
    };
    assert!(matches!(req.save(), Ok(Outcome::Written(_))));
    assert_eq!(mode(&req.path), mode(&usual));
    fs::set_permissions(&req.path, fs::Permissions::from_mode(0o600)).unwrap();
    req.expected = Some(hash("one"));
    req.text = "two".into();
    assert!(matches!(req.save(), Ok(Outcome::Written(_))));
    assert_eq!(mode(&req.path), 0o600);
}
#[cfg(unix)]
#[test]
fn unreadable_open_file_does_not_block_other_documents() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let (doc, locked, alias) = (root.join("a.md"), root.join("b.md"), root.join("c.md"));
    fs::write(&doc, "old").unwrap();
    fs::write(&locked, "secret").unwrap();
    fs::hard_link(&locked, &alias).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    assert!(!same(&locked, &doc));
    // Aliases of an unreadable file are still recognized.
    assert!(same(&locked, &alias));
    let below_file = doc.join("child.md");
    assert!(!same(&below_file, &doc));
    let mut req = WriteRequest {
        path: doc.clone(),
        expected: Some(hash("old")),
        text: "new".into(),
        format: Format::default(),
        occupied: vec![locked, below_file, root.join("missing.md")],
    };
    assert!(matches!(req.save(), Ok(Outcome::Written(_))));
    assert_eq!(fs::read(&doc).unwrap(), b"new");
    req.path = alias;
    assert!(req.save().is_err());
}
#[test]
fn range_units_and_wrapping() {
    let s = "ё👩‍💻e\u{301}\n中";
    assert_eq!(byte_at_utf16(s, 2), None);
    assert!(wrap(s, 1..3, "*").is_none());
    assert!(wrap(s, 6..7, "*").is_none());
    let e = wrap(s, 1..6, "**").unwrap();
    assert_eq!(e.replacement, "**👩‍💻**");
    let e = wrap(s, 9..9, "**").unwrap();
    assert_eq!(e.caret, (1, 2));
    assert_eq!(e.replacement, "****");
    assert_eq!(coordinates(s, s.len()), Some((1, 1)));
}
#[test]
fn schemes_html_and_malformed() {
    for bad in [
        "javascript:alert(1)",
        "data:text/plain,x",
        "file:///etc",
        "mailto:a@b",
        "//example.org",
        "ht\ntps:",
        "cmd:run",
    ] {
        assert!(link(bad).is_none())
    }
    assert!(link("HTTPS://example.org").is_some());
    let s = "<img src='http://x'>\n\n[x](file:///a) ![i](https://x) [valid](https://example.org)\n\n~~~mermaid\nnot a graph";
    let p = parse(s);
    assert_eq!(p.blocks.len(), 3);
    use markdown::mdast::Node;
    assert!(matches!(
        &p.blocks[0].ast.children().unwrap()[0],
        Node::Code(_)
    ));
    let clean = format!("{:?}", p.blocks[1].ast);
    assert!(clean.contains("https://example.org/"));
    assert!(!clean.contains("file:"));
    assert!(!clean.contains("https://x"));
    let anchor = parse("[Привет](#привет)");
    assert!(format!("{:?}", anchor.ast).contains("#привет"));
    let code = parse("~~~rust\nlet value = 42;\n~~~");
    assert!(
        matches!(&code.blocks[0].ast.children().unwrap()[0],Node::Code(c) if c.lang.as_deref()==Some("rust"))
    );
    assert!(matches!(
        &p.blocks[1].extras[..],
        [Extra::Note(_), Extra::Note(_), Extra::Link(..)]
    ));
    assert!(p.blocks[2].text.contains("not a graph"));
}
#[test]
fn media_policy() {
    let file = Some(Path::new("folder/doc.md"));
    for x in [
        "https://e/a.png",
        "//e/a.png",
        "%2f%2fe/a.jpg",
        "https://e/x.svg",
        "data:a.jpeg",
        "C:\\a.png",
    ] {
        assert!(image_path(file, x).is_err())
    }
    assert_eq!(
        image_path(file, "media/a%20b.SVG").unwrap(),
        Path::new("folder/media/a b.SVG")
    );
    let source = "![vector](media/test%2Esvg) after";
    let page = parse(source);
    let html = texodus_core::export::html(source, &page);
    assert!(!html.contains("<img"));
    assert!(html.contains("vector after"));
    assert!(image_path(None, "a.png").is_err());
    assert_eq!(
        image_path(file, "a%20b.jpg").unwrap(),
        Path::new("folder/a b.jpg")
    );
    assert!(dimensions_ok(8000, 5000));
    assert!(!dimensions_ok(8000, 5001));
    assert!(!dimensions_ok(u32::MAX, u32::MAX));
}
#[test]
fn source_map_and_preview_limit() {
    let source = "# Привет\n\n😀\n\n> текст\n";
    let p = parse(source);
    assert_eq!(p.anchor(source.find('😀').unwrap()), 1);
    assert_eq!(p.anchor(source.len()), 2);
    assert_eq!(&source[p.blocks[2].bytes.clone()], "> текст\n");
    assert!(parse(&"中".repeat(100000)).limited)
}
#[test]
fn settings_restore_and_recover() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("prefs.json");
    let s = Settings {
        size: 24,
        sidebar: true,
        ..Settings::default()
    };
    s.store(&path).unwrap();
    assert_eq!(Settings::load(&path), (s, None));
    fs::write(&path, "{").unwrap();
    let (s, msg) = Settings::load(&path);
    assert_eq!(s, Settings::default());
    assert!(msg.is_some())
}

#[test]
fn unrecognized_settings_reset_alone_and_the_original_is_kept() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let copies = || {
        fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| *p != path)
            .collect::<Vec<_>>()
    };
    assert!(Settings::preserve_unreadable(&path).unwrap().is_none());
    let source =
        r#"{"theme":"Dark","scheme":"Future","size":300,"line_height":180,"added_later":[1]}"#;
    fs::write(&path, source).unwrap();
    let (prefs, warning) = Settings::load(&path);
    assert_eq!(
        prefs,
        Settings {
            theme: Theme::Dark,
            line_height: 180,
            ..Settings::default()
        }
    );
    let warning = warning.unwrap();
    assert!(warning.contains("scheme") && warning.contains("size"));
    assert!(!warning.contains("theme") && !warning.contains("added_later"));
    for damaged in [source, "{", "[]"] {
        fs::write(&path, damaged).unwrap();
        let copy = Settings::preserve_unreadable(&path).unwrap().unwrap();
        assert_eq!(fs::read_to_string(&copy).unwrap(), damaged);
        fs::remove_file(copy).unwrap();
    }
    prefs.store(&path).unwrap();
    assert!(Settings::preserve_unreadable(&path).unwrap().is_none());
    assert!(copies().is_empty());
}

#[test]
fn late_completion_does_not_replace_new_savepoint() {
    let mut tabs = Tabs::new(());
    let first = tabs.current().stamp;
    tabs.get_mut(first.id).unwrap().change("A");
    assert!(tabs.saved(tabs.current().stamp, "A", loaded().disk));
    assert!(!tabs.saved(first, "", loaded().disk));
    assert!(!tabs.current().dirty());
}

#[test]
fn export_is_inert() {
    let source =
        "# A\n\n<script>alert(1)</script>\n\n[a](javascript:void)\n\n|X|Y|\n|---|---|\n|Я|B|";
    let out = texodus_core::export::html(source, &parse(source));
    assert!(!out.contains("<script"));
    assert!(!out.contains("href="));
    assert!(out.contains("<td>Я</td>"));
    assert!(out.contains("<h1 id=\"a\">A</h1>"));
}

#[test]
fn unsupported_corpus() {
    let source = include_str!("../../../fixtures/unsupported.md");
    let page = parse(source);
    let notes = page
        .blocks
        .iter()
        .flat_map(|b| &b.extras)
        .filter_map(|e| {
            if let Extra::Note(n) = e {
                Some(n)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    assert_eq!(
        page.blocks
            .iter()
            .flat_map(|b| &b.extras)
            .filter(|e| matches!(e, Extra::InlineMath(_)))
            .count(),
        3
    );
    assert_eq!(notes.iter().filter(|n| n.starts_with("Mermaid")).count(), 3);
    assert_eq!(notes.iter().filter(|n| n.starts_with("Formula")).count(), 2);
    assert_eq!(
        notes
            .iter()
            .filter(|n| n.starts_with("Blocked link"))
            .count(),
        4
    );
    assert!(
        !page
            .blocks
            .iter()
            .flat_map(|b| &b.extras)
            .any(|e| matches!(e, Extra::Link(..)))
    );
}

#[test]
fn stale_preview_cannot_follow_closed_document() {
    let mut tabs = Tabs::new(());
    let stamp = tabs.current().stamp;
    let (release, start) = std::sync::mpsc::channel();
    let task = std::thread::spawn(move || {
        start.recv().unwrap();
        (stamp, parse("older"))
    });
    tabs.close(stamp.id, || ());
    release.send(()).unwrap();
    let (finished, _) = task.join().unwrap();
    assert!(!tabs.valid(finished));
}

#[test]
fn twenty_open_close_cycles() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut tabs = Tabs::new(Preview::default());
    for _ in 0..20 {
        for name in [
            "basic.md",
            "unicode.md",
            "large-10k.md",
            "large-100k.md",
            "long-line.md",
            "unsupported.md",
            "formats/bom.markdown",
            "formats/lf.md",
            "formats/crlf.txt",
            "formats/no-final.md",
        ] {
            let file = open(&root.join(name)).unwrap();
            tabs.loaded(tabs.current().stamp, file, None, parse);
        }
        assert_eq!(tabs.docs.len(), 10);
        for _ in 0..10 {
            tabs.close(tabs.active, Preview::default)
        }
        assert_eq!(tabs.docs.len(), 1);
        assert!(tabs.current().disk.is_none());
        assert!(!tabs.current().dirty());
    }
}

#[test]
#[cfg(target_os = "macos")]
fn mac_metadata_survives_replacement() {
    use std::{os::unix::fs::PermissionsExt, process::Command};
    let dir = tempdir().unwrap();
    let path = dir.path().join("metadata.md");
    fs::write(&path, "before").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    let run = |cmd: &str, args: &[&str]| {
        let result = Command::new(cmd).args(args).arg(&path).output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        String::from_utf8(result.stdout).unwrap()
    };
    run("xattr", &["-w", "dev.texodus.test", "survived"]);
    run("chmod", &["+a", "everyone allow read"]);
    let acl = run("ls", &["-le"])
        .lines()
        .skip(1)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!acl.is_empty());
    let file = open(&path).unwrap().disk;
    let req = WriteRequest {
        path: file.path,
        format: file.format,
        text: "after".into(),
        expected: Some(file.hash),
        occupied: vec![],
    };
    assert!(matches!(req.save().unwrap(), Outcome::Written(_)));
    assert_eq!(fs::read_to_string(&path).unwrap(), "after");
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o640);
    assert_eq!(run("xattr", &["-p", "dev.texodus.test"]).trim(), "survived");
    assert_eq!(
        run("ls", &["-le"])
            .lines()
            .skip(1)
            .collect::<Vec<_>>()
            .join("\n"),
        acl
    );
}

#[test]
fn session_uses_paths_only_and_cli_selects_existing_alias() {
    use texodus_core::session::Session;
    let dir = tempdir().unwrap();
    let path = dir.path().join("session.json");
    assert_eq!(Session::load(&path).unwrap(), Session::default());
    fs::write(&path, "{").unwrap();
    assert!(Session::load(&path).is_err());
    let a = dir.path().join("α.md");
    let b = dir.path().join("β.md");
    let alias = dir.path().join("alias.md");
    fs::write(&a, "first").unwrap();
    fs::write(&b, "second").unwrap();
    fs::hard_link(&a, &alias).unwrap();
    let session = Session {
        paths: vec![a.clone(), dir.path().join("gone"), b.clone()],
        active: Some(b.clone()),
        ..Session::default()
    };
    session.store(&path).unwrap();
    for initial in [None, Some(alias)] {
        let expected = if initial.is_some() { "first" } else { "second" };
        let files = Session::load(&path).unwrap().read_files(initial);
        let mut tabs = Tabs::new(String::new());
        let origin = tabs.current().stamp;
        let errors = files.install(&mut tabs, origin, str::to_owned);
        assert_eq!(errors.len(), 1);
        assert_eq!(tabs.docs.len(), 2);
        assert_eq!(tabs.current().view, expected);
        tabs.blank("DO_NOT_SERIALIZE_BUFFER".into());
        tabs.get_mut(tabs.active)
            .unwrap()
            .change("DO_NOT_SERIALIZE_BUFFER");
        let saved = Session::capture(&tabs);
        assert_eq!(
            saved.paths,
            [a.canonicalize().unwrap(), b.canonicalize().unwrap()]
        );
        assert_eq!(saved.active, None);
        saved.store(&path).unwrap();
        assert!(
            !fs::read_to_string(&path)
                .unwrap()
                .contains("DO_NOT_SERIALIZE_BUFFER")
        );
        session.store(&path).unwrap();
    }
}

#[test]
fn restore_keeps_input_and_focus_during_load() {
    use texodus_core::session::Session;
    let dir = tempdir().unwrap();
    let path = dir.path().join("note.md");
    fs::write(&path, "previous").unwrap();
    for switch in [true, false] {
        let mut tabs = Tabs::new(());
        let origin = tabs.current().stamp;
        let result = Session::default().read_files(Some(path.clone()));
        tabs.get_mut(origin.id)
            .unwrap()
            .change("typed while loading");
        if switch {
            tabs.blank(())
        }
        let active = tabs.active;
        result.install(&mut tabs, origin, |_| ());
        assert_eq!(tabs.active, active);
        assert!(tabs.get(origin.id).unwrap().dirty());
        assert_eq!(tabs.paths().len(), 1);
    }
}

#[test]
fn watch_respects_edits_errors_and_explicit_reload() {
    use texodus_core::sync::External;
    let dir = tempdir().unwrap();
    let path = dir.path().join("note.md");
    fs::write(&path, "first").unwrap();
    let mut tabs = Tabs::new(());
    assert!(!tabs.current().can_auto_save());
    tabs.loaded(tabs.current().stamp, open(&path).unwrap(), None, |_| ());
    let d = tabs.get_mut(tabs.active).unwrap();
    let stale = d.probe().unwrap();
    assert!(!d.can_auto_save());
    fs::write(&path, "second").unwrap();
    let event = stale.read();
    d.change_chunks(["lo", "cal"]);
    assert!(d.can_auto_save());
    assert!(d.reconcile(&stale, event, true).is_none());
    assert_eq!(d.external, None);
    let p = d.probe().unwrap();
    assert!(d.reconcile(&p, p.read(), false).is_none());
    assert!(d.dirty() && !d.can_auto_save());
    assert_eq!(d.external, Some(External::Changed));
    fs::write(&path, "first").unwrap();
    d.reconcile(&p, p.read(), false);
    assert!(d.can_auto_save());
    d.save_error = Some("read only".into());
    assert!(!d.can_auto_save());
    fs::write(&path, "\u{feff}third\r\n").unwrap();
    assert_eq!(d.reconcile(&p, p.read(), true).unwrap(), "third\n");
    assert!(!d.unsaved());
    assert!(d.save_error.is_none());
    assert!(d.disk.as_ref().unwrap().format.crlf);
    let p = d.probe().unwrap();
    fs::remove_file(&path).unwrap();
    d.reconcile(&p, p.read(), false);
    assert_eq!(d.external, Some(External::Missing));
    assert!(d.unsaved());
    fs::write(&path, [0xff]).unwrap();
    assert!(d.reconcile(&p, p.read(), true).is_none());
    assert_eq!(d.external, Some(External::Unreadable));
    fs::write(&path, "healthy").unwrap();
    assert_eq!(d.reconcile(&p, p.read(), false).unwrap(), "healthy");
    assert!(!d.unsaved());
}

#[test]
fn watcher_rejects_old_savepoint_and_save_as_even_without_further_edits() {
    let mut tabs = Tabs::new(());
    tabs.loaded(tabs.current().stamp, loaded(), None, |_| ());
    let stamp = tabs.current().stamp;
    let p = tabs.current().probe().unwrap();
    let mut disk = p.disk.clone();
    disk.hash = hash("\u{feff}A");
    disk.format.bom = true;
    assert!(tabs.saved(stamp, "A", disk.clone()));
    assert!(!tabs.current().accepts(&p));
    let p = tabs.current().probe().unwrap();
    disk.path = "b.md".into();
    assert!(tabs.saved(stamp, "A", disk));
    assert!(!tabs.current().accepts(&p));
}

#[test]
fn old_settings_keep_preferences_and_safe_defaults() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(
        &path,
        r#"{"layout":"Editor","theme":"Dark","size":20,"sync":false}"#,
    )
    .unwrap();
    let (prefs, warning) = Settings::load(&path);
    assert!(warning.is_none());
    assert!(prefs.restore_session && !prefs.auto_save && !prefs.sidebar);
    assert_eq!(prefs.layout, Layout::Editor);
    assert_eq!(prefs.size, 20);
    assert!(!prefs.sync);
}

#[test]
fn explicit_reload_can_discard_edits_if_disk_reverted_during_prompt() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("note.md");
    fs::write(&path, "original").unwrap();
    let mut tabs = Tabs::new(());
    tabs.loaded(tabs.current().stamp, open(&path).unwrap(), None, |_| ());
    let d = tabs.get_mut(tabs.active).unwrap();
    d.change("local");
    let p = d.probe().unwrap();
    fs::write(&path, "other").unwrap();
    d.reconcile(&p, p.read(), false);
    fs::write(&path, "original").unwrap();
    assert_eq!(d.reconcile(&p, p.reload(), true).unwrap(), "original");
    assert!(!d.unsaved());
}

#[cfg(unix)]
#[test]
fn symlink_swap_blocks_automatic_reads_and_writes() {
    use texodus_core::sync::External;
    let dir = tempdir().unwrap();
    let path = dir.path().join("note.md");
    let target = dir.path().join("different.md");
    fs::write(&path, "same").unwrap();
    fs::write(&target, "same").unwrap();
    let mut tabs = Tabs::new(());
    tabs.loaded(tabs.current().stamp, open(&path).unwrap(), None, |_| ());
    let d = tabs.get_mut(tabs.active).unwrap();
    let p = d.probe().unwrap();
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    d.reconcile(&p, p.read(), false);
    assert_eq!(d.external, Some(External::Redirected));
    let (_, req) = tabs.prepare(tabs.active, "local".into(), None).unwrap();
    assert!(matches!(req.save().unwrap(), Outcome::Conflict { .. }));
    assert_eq!(fs::read_to_string(&target).unwrap(), "same");
}

#[cfg(target_os = "linux")]
#[test]
fn linux_user_xattr_survives_replacement() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("note.md");
    fs::write(&path, "previous").unwrap();
    xattr::set(&path, "user.texodus", b"saved").unwrap();
    let mut tabs = Tabs::new(());
    tabs.loaded(tabs.current().stamp, open(&path).unwrap(), None, |_| ());
    let (_, req) = tabs.prepare(tabs.active, "local".into(), None).unwrap();
    assert!(matches!(req.save().unwrap(), Outcome::Written(_)));
    assert_eq!(
        xattr::get(&path, "user.texodus").unwrap().unwrap(),
        b"saved"
    );
}

#[test]
fn pin_move_reopen_restore_and_preserve_dirty_buffer() {
    use texodus_core::session::Session;
    let dir = tempdir().unwrap();
    let mut t = Tabs::new(String::new());
    let mut ids = Vec::new();
    for name in ["a.md", "b.md", "c.md"] {
        let path = dir.path().join(name);
        fs::write(&path, name).unwrap();
        t.loaded(t.current().stamp, open(&path).unwrap(), None, str::to_owned);
        ids.push(t.active);
    }
    t.get_mut(ids[0]).unwrap().change("local");
    t.pin(ids[1]);
    t.move_tab(ids[0], ids[2]);
    t.move_tab(ids[1], ids[2]);
    let titles = |t: &Tabs<String>| t.docs.iter().map(|d| d.title()).collect::<Vec<_>>();
    assert_eq!(titles(&t), ["b.md", "c.md", "a.md"]);
    assert_eq!(t.active, ids[2]);
    assert!(t.get(ids[0]).unwrap().dirty());
    t.close(ids[1], String::new);
    let last = t.recently_closed().unwrap().clone();
    t.loaded(
        t.current().stamp,
        open(&last.path).unwrap(),
        None,
        str::to_owned,
    );
    t.place_reopened(t.active, last);
    assert!(t.recently_closed().is_none());
    assert_eq!(titles(&t), ["b.md", "c.md", "a.md"]);
    let mut restored = Tabs::new(String::new());
    let origin = restored.current().stamp;
    Session::capture(&t)
        .read_files(None)
        .install(&mut restored, origin, str::to_owned);
    assert_eq!(titles(&restored), titles(&t));
    assert!(restored.current().pinned);
    assert_eq!(restored.current().title(), "b.md");
    restored.pin(restored.active);
    assert!(!restored.current().pinned);
    assert_eq!(restored.docs[2].view, "a.md");
}

#[test]
fn linked_font_sizes_keep_the_independent_preview_setting() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let mut prefs = Settings::default();
    assert!(prefs.sync_font_size);
    prefs.adjust_editor_size(2);
    assert_eq!((prefs.size, prefs.preview_font_size()), (17, 17));
    prefs.adjust_preview_size(-1);
    assert_eq!((prefs.size, prefs.preview_font_size()), (16, 16));

    fs::write(&path, r#"{"size":20,"preview_zoom":125}"#).unwrap();
    let (mut prefs, warning) = Settings::load(&path);
    assert!(warning.is_none() && prefs.sync_font_size);
    assert_eq!(prefs.preview_font_size(), 20);
    prefs.sync_font_size = false;
    assert_eq!(prefs.preview_font_size(), 18);
    prefs.adjust_preview_size(1);
    prefs.adjust_editor_size(-2);
    assert_eq!((prefs.size, prefs.preview_font_size()), (18, 19));
    prefs.sync_font_size = true;
    prefs.adjust_preview_size(50);
    assert_eq!((prefs.size, prefs.preview_font_size()), (32, 32));
    prefs.store(&path).unwrap();
    let (mut restored, _) = Settings::load(&path);
    assert_eq!(restored, prefs);
    restored.sync_font_size = false;
    assert_eq!(restored.preview_font_size(), 19);
    restored.adjust_preview_size(-50);
    assert_eq!(restored.preview_font_size(), 11);
    assert!(!fs::read_to_string(path).unwrap().contains("preview_zoom"));
}

#[test]
fn typography_and_color_preferences_round_trip() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let prefs = Settings {
        scheme: Scheme::KitAyu,
        editor_font: Typeface::Courier,
        preview_font: Typeface::Serif,
        preview_size: 18,
        sync_font_size: false,
        line_height: 180,
        document_width: 760,
        sidebar_width: 315,
        show_outline: false,
        workspace_share: 375,
        ..Settings::default()
    };
    prefs.store(&path).unwrap();
    assert_eq!(Settings::load(&path), (prefs, None));
    fs::write(
        &path,
        r#"{"line_height":1,"preview_zoom":400,"document_width":5}"#,
    )
    .unwrap();
    let (s, _) = Settings::load(&path);
    assert_eq!(s.sidebar_width, 203);
    assert!(s.show_workspace && s.show_outline);
    assert_eq!(s.workspace_share, 500);
    Settings {
        sidebar: true,
        show_workspace: false,
        workspace_share: 1200,
        ..prefs
    }
    .store(&path)
    .unwrap();
    let (hidden, _) = Settings::load(&path);
    assert!(!hidden.sidebar && !hidden.show_workspace && !hidden.show_outline);
    assert_eq!(hidden.workspace_share, 999);
    for (width, expected) in [(0, 160), (900, 600)] {
        Settings {
            sidebar_width: width,
            ..prefs
        }
        .store(&path)
        .unwrap();
        assert_eq!(Settings::load(&path).0.sidebar_width, expected);
    }
    assert_eq!(
        (s.scheme, s.line_height, s.preview_size, s.document_width),
        (Scheme::Native, 110, 28, 360)
    );
}

#[test]
fn closed_history_is_bounded_and_excludes_open_files_and_drafts() {
    let mut tabs = Tabs::new(());
    for i in 0..26 {
        let mut file = loaded();
        file.disk.path = format!("{i}.md").into();
        let id = tabs.loaded(tabs.current().stamp, file, None, |_| ());
        tabs.close(id, || ());
    }
    tabs.close(tabs.active, || ());
    let mut file = loaded();
    file.disk.path = "25.md".into();
    tabs.loaded(tabs.current().stamp, file, None, |_| ());
    assert_eq!(tabs.recently_closed().unwrap().path, Path::new("24.md"));
    let mut disk = loaded().disk;
    disk.path = "24.md".into();
    assert!(tabs.saved(tabs.current().stamp, "A", disk));
    for i in (2..24).rev() {
        let path = tabs.recently_closed().unwrap().path.clone();
        assert_eq!(path, Path::new(&format!("{i}.md")));
        tabs.forget_closed(&path);
    }
    assert!(tabs.recently_closed().is_none());
}

#[test]
fn workspace_create_move_never_replaces_files_and_preserves_bytes() {
    use texodus_core::workspace as ws;
    let dir = tempdir().unwrap();
    let a = ws::create(dir.path(), "a.md", false).unwrap();
    fs::write(&a, "Привет 👩🏽‍💻\r\n").unwrap();
    let b = ws::create(dir.path(), "b.md", false).unwrap();
    fs::write(&b, "keep").unwrap();
    assert!(ws::move_entry(&a, &b).is_err());
    assert_eq!(fs::read_to_string(&b).unwrap(), "keep");
    assert!(ws::create(dir.path(), "a.md", false).is_err());
    for name in ["..", "../escape", "a/b", "a\\b", ""] {
        assert!(ws::create(dir.path(), name, false).is_err());
    }
    let folder = ws::create(dir.path(), "folder", true).unwrap();
    let moved = folder.join("a.md");
    ws::move_entry(&a, &moved).unwrap();
    assert!(!a.exists());
    assert_eq!(fs::read_to_string(&moved).unwrap(), "Привет 👩🏽‍💻\r\n");
    assert!(ws::move_entry(&folder, &folder.join("inside")).is_err());
}

#[test]
fn images_are_stored_beside_the_document_without_replacing_files() {
    use texodus_core::{assets, preview};
    let dir = tempdir().unwrap();
    let doc = dir.path().join("note.md");
    fs::write(&doc, "").unwrap();
    let store = |name: &str, bytes: &[u8]| assets::store(&doc, "my media", name, "png", bytes);
    assert_eq!(store("image", b"one").unwrap(), "my%20media/image.png");
    assert_eq!(store("image", b"two").unwrap(), "my%20media/image-2.png");
    // Pasting the same image again does not multiply files.
    assert_eq!(store("image", b"one").unwrap(), "my%20media/image.png");
    let folder = dir.path().join("my media");
    assert_eq!(fs::read(folder.join("image.png")).unwrap(), b"one");
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
    for (name, url) in [
        ("Снимок 10:15 (2)", "my%20media/Снимок-10-15-%282%29.png"),
        ("../../up", "my%20media/-..-up.png"),
        ("100% #1", "my%20media/100%25-%231.png"),
        ("...", "my%20media/image-3.png"),
    ] {
        assert_eq!(store(name, name.as_bytes()).unwrap(), url);
        // The preview finds the file by the same link.
        let path = preview::image_path(Some(&doc), url).unwrap();
        assert_eq!(fs::read(path).unwrap(), name.as_bytes());
    }
    assert!(store(&"я".repeat(300), b"long").is_ok());
    let source = assets::markdown("a [b]", "my%20media/%282%29.png");
    assert_eq!(source, r"![a \[b\]](my%20media/%282%29.png)");
    assert!(texodus_core::export::html("", &parse(&source)).contains("a [b]"));
    fs::write(dir.path().join("file"), "keep").unwrap();
    assert!(assets::store(&doc, "file", "image", "png", b"x").is_err());
    assert_eq!(
        assets::nearby(&doc, &folder.join("image.png")).unwrap(),
        "my%20media/image.png"
    );
    assert!(assets::nearby(&folder.join("other.md"), &doc).is_none());
}

#[test]
fn preview_line_numbers_are_shown_until_turned_off() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    fs::write(&path, r#"{"size":20}"#).unwrap();
    let (mut prefs, warning) = Settings::load(&path);
    assert!(warning.is_none() && prefs.preview_lines);
    prefs.preview_lines = false;
    prefs.store(&path).unwrap();
    assert!(!Settings::load(&path).0.preview_lines);
}

#[test]
fn reused_blocks_know_their_new_source_line() {
    let source = "---\ntitle: x\n---\n\n# One\n\ntext\nmore\n\n   indented\n";
    let lines = |p: &Preview| p.blocks.iter().map(|b| b.line).collect::<Vec<_>>();
    let before = Preview::live(source, &Preview::default());
    let shown = lines(&before);
    assert!(shown.ends_with(&[4, 6, 9]), "{shown:?}");
    for b in &before.blocks {
        assert_eq!(source[..b.bytes.start].matches('\n').count(), b.line);
    }
    let after = Preview::live(&source.replace("# One", "new\n\n# One"), &before);
    assert!(after.reused >= 3);
    assert!(lines(&after).ends_with(&[4, 6, 8, 11]));
}

#[test]
fn every_source_line_belongs_to_one_preview_block() {
    for source in [
        "text",
        "\n\n# One\n\n\ntwo\nthree\n\n[a]: https://example.com\n\n- x\n\n- y\n\n\n",
        "```\ncode\n\n```\n***\nlast\n",
        "a[^1]\n\n[^1]: note\n\nb\n",
    ] {
        let page = Preview::live(source, &Preview::default());
        let mut seen = page
            .blocks
            .iter()
            .flat_map(|b| b.line - b.before..b.line + b.rows + b.after)
            .collect::<Vec<_>>();
        seen.sort_unstable();
        let total = source.matches('\n').count() + 1;
        assert_eq!(seen, (0..total).collect::<Vec<_>>(), "{source:?}");
    }
    let list = Preview::live("- a\n- b\n\ntext\n", &Preview::default());
    assert_eq!((list.blocks[0].rows, list.blocks[0].after), (2, 1));
}

#[test]
fn image_folder_setting_accepts_only_one_folder_name() {
    use texodus_core::settings::FolderName;
    assert_eq!(Settings::default().image_folder.as_str(), "assets");
    for bad in ["", " ", ".", "..", "a/b", r"a\b", "a:b", "dir.", "a\nb"] {
        assert!(FolderName::new(bad).is_none(), "{bad:?}");
    }
    let dir = tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let prefs = Settings {
        image_folder: FolderName::new(" Вложения ").unwrap(),
        ..Settings::default()
    };
    prefs.store(&path).unwrap();
    assert!(fs::read_to_string(&path).unwrap().contains(r#""Вложения""#));
    assert_eq!(Settings::load(&path), (prefs, None));
    fs::write(&path, r#"{"size":20,"image_folder":"../x"}"#).unwrap();
    let (prefs, warning) = Settings::load(&path);
    assert_eq!((prefs.size, prefs.image_folder.as_str()), (20, "assets"));
    assert!(warning.unwrap().contains("image_folder"));
}

#[test]
fn rename_can_change_only_letter_case() {
    use texodus_core::workspace as ws;
    let dir = tempdir().unwrap();
    let names = || {
        let mut names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    let a = ws::create(dir.path(), "заметка.md", false).unwrap();
    fs::write(&a, "text").unwrap();
    let renamed = a.with_file_name("Заметка.md");
    ws::move_entry(&a, &renamed).unwrap();
    let folder = ws::create(dir.path(), "docs", true).unwrap();
    ws::move_entry(&folder, &folder.with_file_name("Docs")).unwrap();
    assert_eq!(names(), ["Docs", "Заметка.md"]);
    assert_eq!(fs::read_to_string(&renamed).unwrap(), "text");
    // Another name for the same file is still a separate entry.
    let link = dir.path().join("link.md");
    fs::hard_link(&renamed, &link).unwrap();
    assert!(ws::move_entry(&renamed, &link).is_err());
    assert_eq!(names(), ["Docs", "link.md", "Заметка.md"]);
}

#[test]
fn builds_and_version_control_do_not_refresh_the_tree() {
    use std::collections::HashSet;
    use texodus_core::workspace::relevant;
    let root = Path::new("/work/target/site");
    let closed = HashSet::from([root.to_owned()]);
    let check = |expanded: &HashSet<_>, path: &str| relevant(root, expanded, &root.join(path));
    for path in ["a.md", "docs/a.png", "target", "vendor", "docs"] {
        assert!(check(&closed, path), "{path}");
    }
    for path in [
        ".git",
        ".git/index",
        "docs/.a.md.swp",
        "target/debug",
        "target/debug/app",
        "web/node_modules/x/readme.md",
    ] {
        assert!(!check(&closed, path), "{path}");
    }
    // An expanded folder stays up to date.
    let expanded = HashSet::from([root.to_owned(), root.join("target")]);
    assert!(check(&expanded, "target/debug"));
    assert!(!check(&expanded, "target/debug/app"));
    assert!(relevant(root, &closed, Path::new("/elsewhere/a.md")));
}

#[test]
fn workspace_session_round_trip_remaps_paths_and_keeps_recent_bounded() {
    use texodus_core::{session::Session, workspace::Workspace};
    let dir = tempdir().unwrap();
    let mut ws = Workspace {
        root: Some(dir.path().into()),
        ..Default::default()
    };
    for i in 0..45 {
        ws.remember(dir.path().join(format!("{i}.md")));
    }
    assert_eq!(ws.recent.len(), 40);
    let from = dir.path().join("44.md");
    let to = dir.path().join("renamed.md");
    ws.selected = Some(from.clone());
    ws.moved(&from, &to);
    assert_eq!(ws.recent[0], to);
    assert_eq!(ws.recent[0].as_os_str(), to.as_os_str());
    assert_eq!(ws.selected.as_ref(), Some(&to));
    let state = Session {
        workspace: ws,
        ..Default::default()
    };
    let file = dir.path().join("session.json");
    state.store(&file).unwrap();
    assert_eq!(Session::load(&file).unwrap(), state);
    fs::write(&file, r#"{"paths":[],"active":null}"#).unwrap();
    assert_eq!(
        Session::load(&file).unwrap().workspace,
        Workspace::default()
    );
}

#[test]
fn workspace_index_and_fuzzy_search() {
    use texodus_core::workspace as ws;
    let dir = tempdir().unwrap();
    for folder in ["nested", ".git", "node_modules", "target"] {
        fs::create_dir(dir.path().join(folder)).unwrap();
    }
    for name in [
        "nested/Пример.md",
        "notes.MD",
        ".git/hidden.md",
        "target/build.md",
        "node_modules/a.md",
        "image.png",
    ] {
        fs::write(dir.path().join(name), "test").unwrap();
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.path(), dir.path().join("loop")).unwrap();
    let index = ws::index(dir.path()).unwrap();
    assert_eq!(index.paths.len(), 2);
    assert!(!index.limited);
    assert_eq!(ws::rank("nested/Пример.md", "пм"), Some(3));
    assert!(ws::rank("nested/Пример.md", "пример") < ws::rank("nested/Пример.md", "прм"));
    assert!(ws::rank("nested/Пример.md", "unknown").is_none());
    let path = dir.path().join("space 👩🏽‍💻.md");
    let url = url::Url::from_file_path(&path).unwrap().to_string();
    assert_eq!(ws::file_url(&url), Some(path));
    assert!(ws::file_url("https://example.com/a.md").is_none());
}

#[test]
fn formatting_toggles_preserve_unicode_and_block_context() {
    use texodus_core::markdown::{self as md, Format::*};
    let apply = |s: &str, r: std::ops::Range<usize>, f| {
        let e = md::format(s, r, f).unwrap();
        let mut result = s.to_string();
        result.replace_range(e.range, &e.text);
        (result, e.selection)
    };
    let source = "👩🏽‍💻 café";
    let (bold, r) = apply(source, 0..source.len(), Bold);
    assert_eq!(bold, format!("**{source}**"));
    assert_eq!(apply(&bold, r, Bold).0, source);
    assert_eq!(apply("**word**", 0..8, Italic).0, "***word***");
    for (source, command, joined, plain) in [
        ("**a** and **b**", Bold, "**a and b**", "a and b"),
        ("*a* **b** *c*", Italic, "*a **b** c*", "a **b** c"),
        ("<u>a</u> <u>b</u>", Underline, "<u>a b</u>", "a b"),
        ("\x60a\x60 \x60b\x60", Code, "\x60a b\x60", "a b"),
    ] {
        let (text, r) = apply(source, 0..source.len(), command);
        assert_eq!(text, joined);
        assert_eq!(apply(&text, r, command).0, plain);
    }
    assert_eq!(apply("**a** and **b**", 2..13, Bold).0, "**a and b**");
    // Literal markers inside one formatted part are not boundaries.
    assert_eq!(apply("**2 ** 3**", 0..10, Bold).0, "2 ** 3");
    assert_eq!(apply(r"*a\* b*", 0..7, Italic).0, r"a\* b");
    let source = "> - [x] one\n> - two\n\nend";
    let (heads, r) = apply(source, 0..source.len(), Heading(2));
    assert_eq!(heads, "> ## one\n> ## two\n\n## end");
    assert_eq!(apply(&heads, r, Heading(2)).0, "> one\n> two\n\nend");
    assert_eq!(apply("one\ntwo", 0..4, Bullet).0, "- one\ntwo");
    assert!(md::format("👩🏽‍💻", 0..4, Bold).is_none());
    assert!(apply("keep me", 0..7, Table).0.ends_with("keep me"));
    assert!(apply("keep me", 0..7, Rule).0.ends_with("keep me"));
}
#[test]
fn block_formats_start_on_an_empty_line() {
    use texodus_core::markdown::{self as md, Format::*};
    for (command, expected) in [
        (Bullet, "- "),
        (Ordered, "1. "),
        (Task, "- [ ] "),
        (Quote, "> "),
        (Heading(2), "## "),
    ] {
        for (source, at, before, after) in [("", 0, "", ""), ("one\n\ntwo", 4, "one\n", "\ntwo")] {
            let e = md::format(source, at..at, command).unwrap();
            let mut s = source.to_string();
            s.replace_range(e.range, &e.text);
            assert_eq!(s, format!("{before}{expected}{after}"));
            let cursor = before.len() + expected.len();
            assert_eq!(e.selection, cursor..cursor);
            // The same command removes the marker again.
            let e = md::format(&s, e.selection, command).unwrap();
            s.replace_range(e.range, &e.text);
            assert_eq!(s, source);
        }
    }
    assert!(md::format("", 0..0, Paragraph).is_none());
}
#[test]
fn enter_between_marker_and_text_keeps_the_marker() {
    use texodus_core::markdown as md;
    // The cursor is marked with a bar.
    for (input, expected) in [
        ("# |Title", "\n# |Title"),
        ("a\n> ## |Title\nb", "a\n> \n> ## |Title\nb"),
        ("- |item", "- \n- |item"),
        ("  3. |item", "  3. \n  4. |item"),
        ("* [x] |done", "* [ ] \n* [x] |done"),
        ("> |text", "> \n> |text"),
        ("- |\n- next", "|\n- next"),
        ("# |", "|"),
    ] {
        let at = input.find('|').unwrap();
        let mut s = input.replace('|', "");
        let e = md::enter(&s, at..at).unwrap();
        s.replace_range(e.range, &e.text);
        s.insert(e.selection.start, '|');
        assert_eq!(s, expected, "{input}");
    }
}
#[test]
fn smart_markdown_enter_indent_and_pairs() {
    use texodus_core::markdown::{self as md, Format};
    for (input, expected) in [
        ("- one", "- one\n- "),
        ("- [x] done", "- [x] done\n- [ ] "),
        ("* [x] done", "* [x] done\n* [ ] "),
        ("> * * *", "> * * *\n> "),
        ("* * item", "* * item\n* "),
        ("9) item", "9) item\n10) "),
        ("> text", "> text\n> "),
        ("- ", ""),
        ("  - ", "  "),
    ] {
        let e = md::enter(input, input.len()..input.len()).unwrap();
        let mut s = input.to_string();
        s.replace_range(e.range, &e.text);
        assert_eq!(s, expected);
    }
    for rule in ["* * *", "- - -", "- ---"] {
        assert!(md::enter(rule, rule.len()..rule.len()).is_none(), "{rule}");
    }
    assert!(md::enter("\x60\x60\x60md\n- code", 12..12).is_none());
    let e = md::format("- one\n- two", 0..11, Format::Indent).unwrap();
    assert_eq!(e.text, "  - one\n  - two");
    assert!(md::pair(Some('n'), None, "", '\'').is_none());
    assert!(md::pair(None, Some(')'), "", ')').unwrap().3);
    assert_eq!(md::pair(None, None, "word", '[').unwrap().0, "[word]");
}
#[test]
fn search_unicode_regex_word_boundaries_and_atomic_replace() {
    use texodus_core::search::{self as s, Options};
    let o = Options {
        regex: true,
        case_sensitive: false,
        whole_word: true,
    };
    let found = s::find("кот котик КОТ", "(кот)", o, "${1}!").unwrap();
    assert_eq!(found.matches.len(), 2);
    assert_eq!(found.matches[1].replacement, "КОТ!");
    assert_eq!(
        s::replace_all("кот котик КОТ", "(кот)", o, "${1}!").unwrap(),
        ("кот! котик КОТ!".into(), 2)
    );
    assert!(s::find("a", "(", o, "").is_err());
    assert_eq!(
        s::replace_all(
            "a\nb",
            "^",
            Options {
                whole_word: false,
                ..o
            },
            "> "
        )
        .unwrap()
        .0,
        "> a\n> b"
    );
    assert!(
        s::find("cafe\u{301}", "cafe", o, "")
            .unwrap()
            .matches
            .is_empty()
    );
    assert_eq!(
        s::find("cafe\u{301}", "cafe\u{301}", o, "")
            .unwrap()
            .matches
            .len(),
        1
    );
    let literal = Options::default();
    assert_eq!(
        s::replace_all("a a", "a", literal, "$1").unwrap().0,
        "$1 $1"
    );
    assert_eq!(
        s::find("👩🏽‍💻 café", "👩🏽‍💻", literal, "").unwrap().matches[0].range,
        0.."👩🏽‍💻".len()
    );
    let many = "a".repeat(10020);
    assert!(s::find(&many, "a", literal, "b").unwrap().limited);
    assert_eq!(s::replace_all(&many, "a", literal, "b").unwrap().1, 10020);
}
#[test]
fn whole_word_regex_tries_every_alternative() {
    use texodus_core::search::{self as s, Options};
    let o = Options {
        regex: true,
        case_sensitive: true,
        whole_word: true,
    };
    let found = s::find("ab a abc кот-аб", "a|ab|(к|кот)", o, "<$1>").unwrap();
    let ranges: Vec<_> = found.matches.iter().map(|m| m.range.clone()).collect();
    assert_eq!(ranges, [0..2, 3..4, 9..15]);
    assert_eq!(found.matches[2].replacement, "<кот>");
    assert_eq!(s::replace_all("ab abc", "a|ab", o, "x").unwrap().0, "x abc");
    // Wrapping the query must not make an invalid one valid.
    assert!(s::find("ab", "a)(b", o, "").is_err());
}
#[test]
fn preview_matcher_finds_places_inside_words() {
    use texodus_core::search::{Matcher, Options};
    let options = Options::default();
    let matcher = Matcher::new("script", options).unwrap();
    let text = "Сценарий: description, SCRIPT";
    let found = matcher.ranges(text);
    assert_eq!(
        found.into_iter().map(|r| &text[r]).collect::<Vec<_>>(),
        ["script", "SCRIPT"]
    );
    let words = Matcher::new(
        "script",
        Options {
            whole_word: true,
            ..options
        },
    );
    assert_eq!(words.unwrap().ranges(text).len(), 1);
    assert!(Matcher::new("", options).is_none());
}
#[test]
fn project_search_reads_open_edits_and_reports_places() {
    use texodus_core::{project_search as ps, search::Options};
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    fs::create_dir(root.join("sub")).unwrap();
    fs::create_dir(root.join("target")).unwrap();
    fs::write(root.join("a.md"), "\u{feff}Первая\r\n  кот и КОТ\r\n").unwrap();
    fs::write(root.join("sub/b.txt"), "saved кот").unwrap();
    fs::write(root.join("target/c.md"), "кот").unwrap();
    fs::write(root.join("d.rs"), "кот").unwrap();
    fs::write(root.join("bad.md"), [0xff, 0xfe, 0x00]).unwrap();
    let edited = root.join("sub/b.txt");
    let run = |query: &str, options| {
        let mut files = vec![];
        let summary = ps::search(
            &root,
            query,
            options,
            |path| (path == edited).then(|| "one\ntwo кот three".to_string()),
            |file| {
                files.extend(file);
                true
            },
        );
        (files, summary)
    };
    let (files, summary) = run("кот", Options::default());
    let summary = summary.unwrap();
    assert_eq!((summary.skipped, summary.limited), (1, false));
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].path, root.join("a.md"));
    let hits = &files[0].hits;
    assert_eq!(hits.iter().map(|h| h.line).collect::<Vec<_>>(), [2, 2]);
    assert_eq!(hits[1].excerpt, "кот и КОТ");
    assert_eq!(&hits[1].excerpt[hits[1].mark.clone()], "КОТ");
    // Offsets fit the normalized text of the editor.
    let text = open(&root.join("a.md")).unwrap().text;
    assert_eq!(&text[hits[1].range.clone()], "КОТ");
    // Unsaved text of an open document replaces the file.
    assert_eq!(files[1].hits[0].line, 2);
    assert_eq!(files[1].hits[0].excerpt, "two кот three");
    let regex = Options {
        regex: true,
        ..Options::default()
    };
    assert!(run("(", regex).1.is_err());
    assert!(run("^", regex).0.is_empty());
    assert!(run("", Options::default()).0.is_empty());
    let (files, _) = run(r"one\ntwo", regex);
    assert_eq!(files[0].hits[0].excerpt, "one");
    // A match follows edits made after the search.
    let hit = &files[0].hits[0];
    assert_eq!(hit.locate("one\ntwo"), Some(0..7));
    assert_eq!(hit.locate("new one\ntwo"), Some(4..11));
    assert_eq!(hit.locate("gone"), None);
}
#[test]
fn project_search_is_bounded_and_can_stop() {
    use texodus_core::{project_search as ps, search::Options};
    let dir = tempdir().unwrap();
    let long = format!("{}needle{}", "я".repeat(5000), "z".repeat(5000));
    fs::write(dir.path().join("1.md"), &long).unwrap();
    fs::write(dir.path().join("2.md"), "needle ".repeat(ps::LIMIT)).unwrap();
    fs::write(dir.path().join("3.md"), "needle").unwrap();
    let mut files = vec![];
    let options = Options::default();
    let summary = ps::search(
        dir.path(),
        "needle",
        options,
        |_| None,
        |f| {
            files.extend(f);
            true
        },
    );
    assert!(summary.unwrap().limited);
    assert_eq!(files.iter().map(|f| f.hits.len()).sum::<usize>(), ps::LIMIT);
    let hit = &files[0].hits[0];
    assert!(hit.excerpt.chars().count() < 300);
    assert_eq!(&hit.excerpt[hit.mark.clone()], "needle");
    let mut calls = 0;
    ps::search(
        dir.path(),
        "needle",
        options,
        |_| None,
        |_| {
            calls += 1;
            false
        },
    )
    .unwrap();
    assert_eq!(calls, 1);
}
#[test]
fn search_starts_from_the_cursor() {
    use texodus_core::search::{self as s, Options};
    let found = s::find("a a a", "a", Options::default(), "")
        .unwrap()
        .matches;
    for (selection, next, previous) in [
        (0..0, 0, 2),
        (1..1, 1, 0),
        (2..3, 2, 0),
        (4..5, 0, 1),
        (5..5, 0, 2),
    ] {
        assert_eq!(s::beside(&found, &selection, false), Some(next));
        assert_eq!(s::beside(&found, &selection, true), Some(previous));
    }
    assert_eq!(s::at_or_after(&found, 2), Some(1));
    assert_eq!(s::beside(&[], &(0..0), false), None);
}
#[test]
fn toc_anchors_preview_text_and_hex_colors() {
    use texodus_core::markdown as md;
    let s = "# **Привет**\n## Same\n## Same\n## Same-1\nSetext\n---\n> ## Quoted\n\x60\x60\x60md\n# not heading\n\x60\x60\x60\n";
    let toc = md::table_of_contents(s);
    assert!(toc.contains("[Привет](#привет)"));
    assert!(toc.contains("(#same-1)"));
    assert!(toc.contains("(#same-1-1)"));
    assert!(toc.contains("[Setext](#setext)"));
    assert!(toc.contains("[Quoted](#quoted)"));
    assert!(!toc.contains("not heading"));
    assert_eq!(
        md::visible_text("**bold** and [link](https://x.test)").trim(),
        "bold and link"
    );
    for text in [
        "#123 #333 #000 #fff #f80 #add",
        "#1234 #38f8 #12345 #1234567 #aabbccdd",
        "#Facade",
        "&#123456;",
        "[x](#aabbcc) [y](#aabbcc-def)",
        "page#aabbcc /#aabbcc",
    ] {
        assert!(md::colors(text).is_empty(), "{text}");
    }
    let colors = md::colors("#123456 (#AABBCC), #333333");
    assert_eq!(colors.len(), 3);
    assert_eq!(colors[0].rgba, 0x123456ff);
    assert_eq!(colors[1].rgba, 0xaabbccff);
    assert_eq!(colors[1].literal, "#AABBCC");
}

#[test]
fn shared_gfm_ast_drives_preview_and_html() {
    use markdown::mdast::Node;
    let source = "---\ntitle: example\n---\n\nSetext\n======\n\n7. first\n\n   second paragraph\n\n   - [ ] nested **task**\n   - [x] done\n\n> quote with ~~strike~~ and [reference][site]\n\n| A | B |\n| :--- | ---: |\n| **left** | right |\n\nline one  \nline two\n\n![image][media]\n\nA note[^n] and again[^n].\n\n[^n]: Note with *emphasis*.\n\n[site]: https://example.test/a_(b) \"title\"\n[media]: media/a%20b.png\n";
    let model = parse(source);
    let html = texodus_core::export::html(source, &model);
    assert_eq!(html, texodus_core::export::html("different source", &model));
    assert!(html.contains("<ol start=\"7\">"));
    assert!(html.contains("<strong>task</strong>"));
    assert!(html.contains("align=\"right\""));
    assert!(html.contains("<del>strike</del>") && html.contains("<br>"));
    assert!(html.contains("https://example.test/a_(b)"));
    assert!(html.contains("media/a%20b.png"));
    assert!(html.contains("id=\"texodus-fn-1\"") && html.contains("id=\"texodus-fnref-1-2\""));
    assert!(model.anchor_byte("texodus-fn-1").is_some());
    assert_eq!(model.headings[0].slug, "setext");
    assert_eq!(model.blocks.iter().flat_map(|b| &b.tasks).count(), 2);
    assert!(
        model
            .blocks
            .iter()
            .any(|b| matches!(&b.ast.children().unwrap()[0],Node::List(l) if l.start==Some(7)))
    );
    assert!(
        model
            .blocks
            .iter()
            .any(|b| matches!(&b.ast.children().unwrap()[0], Node::Table(_)))
    );
}

#[test]
fn block_cache_reuses_duplicates_and_invalidates_changed_references() {
    use std::sync::Arc;
    let source = "# A\n\nsame\n\nsame\n\n[link][site]\n\n[site]: https://a.test\n";
    let before = parse(source);
    let updated = Preview::update(&format!("inserted\n\n{source}"), &before);
    assert_eq!(updated.reused, before.blocks.len());
    for (old, new) in before.blocks.iter().zip(&updated.blocks[1..]) {
        assert_eq!(old.id, new.id);
        assert!(Arc::ptr_eq(&old.ast, &new.ast));
        assert_eq!(new.bytes.start, old.bytes.start + "inserted\n\n".len());
    }
    assert_ne!(before.blocks[1].id, before.blocks[2].id);
    let next = Preview::update(
        &format!(
            "inserted\n\n{}",
            source.replace("https://a.test", "https://b.test")
        ),
        &updated,
    );
    assert_eq!(next.reused, updated.blocks.len() - 1);
    let old = updated
        .blocks
        .iter()
        .find(|b| b.source.contains("[link]"))
        .unwrap();
    let new = next
        .blocks
        .iter()
        .find(|b| b.source.contains("[link]"))
        .unwrap();
    assert_ne!(old.id, new.id);
    assert!(texodus_core::export::html("", &next).contains("https://b.test"));
}

#[test]
fn nested_task_edits_preserve_unicode_and_reject_stale_state() {
    use texodus_core::document;
    let source = "汉\n\n> - [ ] 👩🏽‍💻\n>   - [x] nested\n\n~~~md\n- [ ] literal\n~~~\n";
    let model = parse(source);
    let tasks = model
        .blocks
        .iter()
        .flat_map(|b| &b.tasks)
        .collect::<Vec<_>>();
    assert_eq!(tasks.len(), 2);
    let edit = document::toggle_task(source, tasks[0]).unwrap();
    let mut changed = source.to_owned();
    changed.replace_range(edit.range.clone(), &edit.text);
    assert_eq!(changed, source.replacen("[ ]", "[x]", 1));
    assert!(document::toggle_task(&changed, tasks[0]).is_none());
    assert_eq!(source.len(), changed.len());
    assert_eq!(&source[edit.range], " ");
}

#[test]
fn ast_uri_policy_applies_to_reference_and_automatic_links() {
    use markdown::mdast::Node;
    fn check(node: &Node) {
        match node {
            Node::Link(n) => assert!(n.url.starts_with('#') || link(&n.url).is_some()),
            Node::Image(n) => assert!(texodus_core::document::local_image(&n.url)),
            Node::Html(_)
            | Node::LinkReference(_)
            | Node::ImageReference(_)
            | Node::Definition(_) => panic!("unresolved or untrusted AST node"),
            _ => {}
        }
        if let Some(children) = node.children() {
            for c in children {
                check(c)
            }
        }
    }
    let source = "[bad][x] ![remote][m] <javascript:run> www.example.test\n\n[x]: javascript:run\n[m]: https://example.test/remote.png\n\n<script>run()</script>\n\n[good](https://example.test/a_(b))\n";
    let model = parse(source);
    check(&model.ast);
    let html = texodus_core::export::html(source, &model);
    assert!(!html.contains("<script>") && !html.contains("src=\"http"));
    assert!(!html.contains("href=\"javascript:"));
    assert!(html.contains("https://example.test/a_(b)"));
}

#[test]
fn oversized_block_guard_retains_source_and_later_headings() {
    let deep = format!("{}text\n", "> ".repeat(512));
    let limited = parse(&deep);
    assert!(limited.limited);
    assert_eq!(limited.blocks[0].source.as_ref(), deep);
    for (open, close) in [
        ("<script>", "</script>"),
        ("<div>", ""),
        ("$$", "$$"),
        ("~~~md", "~~~"),
    ] {
        let opaque = format!(
            "{open}\n{}# Hidden\n![not an image](media/bands.png)\n{close}\n\n# Visible\n",
            "line\n".repeat(30000)
        );
        let page = parse(&opaque);
        assert!(page.limited);
        assert_eq!(
            page.headings
                .iter()
                .map(|h| h.label.as_str())
                .collect::<Vec<_>>(),
            vec!["Visible"]
        );
        assert!(
            !page
                .blocks
                .iter()
                .flat_map(|b| &b.extras)
                .any(|e| matches!(e, Extra::Image(..)))
        );
    }
    let source = format!("{}\n\n# Later\n", "x".repeat(130001));
    let model = parse(&source);
    assert!(model.limited);
    assert_eq!(model.headings[0].slug, "later");
    assert!(model.blocks.iter().all(|b| b.bytes.start > 130000));
    assert!(texodus_core::document::plain(&model.ast).starts_with(&"x".repeat(100)));
}

#[test]
fn display_math_preserves_source_and_distinguishes_examples() {
    let source =
        "$$\n\\frac{a}{b}\n$$\n\n$$x^2$$\n\n$x$\n\nA $$x$$ B\n\n~~~tex\nx^2\n~~~\n\n$$\nunfinished";
    let page = parse(source);
    assert_eq!(
        page.blocks
            .iter()
            .map(|b| b.display_math)
            .collect::<Vec<_>>(),
        [true, true, false, false, false, false]
    );
    for b in &page.blocks {
        assert_eq!(b.source.as_ref(), &source[b.bytes.clone()]);
    }
    let next = Preview::update(&format!("Intro\n\n{source}"), &page);
    assert_eq!(next.blocks[2].id, page.blocks[1].id);
    assert_eq!(next.blocks[2].text, "x^2");
}

#[test]
fn inline_math_is_distinct_from_code_and_preserves_search_and_export() {
    let source = "Текст $a<b$ и **$x^2$**. \x60$code$\x60 и \\$5.\n\n- $x^2$\n";
    let page = parse(source);
    let formulas = page
        .blocks
        .iter()
        .flat_map(|b| &b.extras)
        .filter_map(|e| match e {
            Extra::InlineMath(value) => Some(value.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(formulas, ["a<b", "x^2", "x^2"]);
    assert!(page.blocks[0].text.contains("$a<b$"));
    assert!(texodus_core::export::html(source, &page).contains("<code>$a&lt;b$</code>"));
}

#[test]
fn prices_and_shell_variables_are_not_formulas() {
    let formulas = |source: &str| {
        parse(source)
            .blocks
            .into_iter()
            .flat_map(|b| b.extras)
            .filter_map(|e| match e {
                Extra::InlineMath(value) => Some(value),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    for source in [
        "It costs $5 and $10 today.\n",
        "От $5 до $10, а потом $20.\n",
        "Set $HOME and $PATH now\n",
        "Range $5-$10\n",
        "a $ x$ b\n",
        "a $x $ b\n",
        "a $x\n$ b\n",
        "one $\n",
    ] {
        let page = parse(source);
        assert!(formulas(source).is_empty(), "{source}");
        assert_eq!(page.blocks[0].text.trim(), source.trim());
    }
    // A rejected dollar neither hides a later formula nor swallows other markup.
    assert_eq!(formulas("Pay $5 for $x^2$ and $y$.\n"), ["x^2", "y"]);
    assert_eq!(formulas("$x$, ($y$) $a b$-axis\n"), ["x", "y", "a b"]);
    assert_eq!(formulas("$a +\nb$\n").len(), 1);
    assert_eq!(formulas("text $$ x $$ text\n").len(), 1);
    let page = parse("$5 *or* $10\n");
    assert!(texodus_core::export::html("", &page).contains("$5 <em>or</em> $10"));
}

#[test]
fn crash_recovery_preserves_conflicts_order_and_positions() {
    use texodus_core::{
        session::{Position, Session, store_draft},
        sync::External,
    };
    let temp = tempdir().unwrap();
    let root = temp.path();
    let file = root.join("saved.md");
    fs::write(&file, b"\xef\xbb\xbfhello\r\n").unwrap();
    let mut tabs = Tabs::new(());
    tabs.loaded(tabs.current().stamp, open(&file).unwrap(), None, |_| ());
    tabs.docs[0].change("edited\n");
    tabs.blank(());
    tabs.docs[1].change("🌍");
    tabs.pin(tabs.active);
    let mut session = Session::capture(&tabs);
    let position = Position {
        selection: 0..4,
        x: 0,
        y: -800,
        block: 9,
        offset: 12,
    };
    for (doc, text) in tabs.docs.iter().zip(["🌍", "edited\n"]) {
        let key = session
            .remember(doc, tabs.active == doc.stamp.id, position.clone(), true)
            .unwrap();
        store_draft(root, key, [text].into_iter()).unwrap();
    }
    let path = root.join("session.json");
    session.store(&path).unwrap();
    assert!(!fs::read_to_string(&path).unwrap().contains("edited"));
    for expected in [None, Some(External::Changed), Some(External::Missing)] {
        match expected {
            Some(External::Changed) => fs::write(&file, "different").unwrap(),
            Some(External::Missing) => fs::remove_file(&file).unwrap(),
            _ => {}
        }
        let mut state = Session::load(&path).unwrap();
        state.only_drafts();
        let recovered = state.recover(None, Some(root));
        assert_eq!(recovered.recovered, 2);
        let mut restored = Tabs::new((String::new(), Position::default()));
        let origin = restored.current().stamp;
        assert!(
            recovered
                .install_with(&mut restored, origin, |s, pos| (s.to_owned(), pos))
                .is_empty()
        );
        assert_eq!(restored.docs.len(), 2);
        assert!(restored.current().pinned && restored.current().dirty());
        assert_eq!(restored.current().view, ("🌍".to_owned(), position.clone()));
        let file_doc = &mut restored.docs[1];
        assert_eq!(file_doc.external, expected);
        assert_eq!(file_doc.can_auto_save(), expected.is_none());
        assert_eq!(file_doc.view.0, "edited\n");
        assert_eq!(
            file_doc.disk.as_ref().unwrap().format,
            Format {
                bom: true,
                crlf: true
            }
        );
        file_doc.change("hello\n");
        assert!(!file_doc.dirty());
    }
    fs::write(&file, "edited\n").unwrap();
    let restored = session.recover(Some(file.clone()), Some(root));
    assert_eq!(restored.recovered, 1);
    let mut tabs = Tabs::new(String::new());
    let origin = tabs.current().stamp;
    restored.install(&mut tabs, origin, str::to_owned);
    assert_eq!(tabs.docs.len(), 2);
    assert!(!tabs.current().unsaved());
    assert_eq!(fs::read_to_string(file).unwrap(), "edited\n");
}
#[test]
fn damaged_or_uncommitted_recovery_does_not_replace_text() {
    use texodus_core::session::{Session, draft_path, store_draft};
    let dir = tempdir().unwrap();
    let mut tabs = Tabs::new(());
    tabs.docs[0].change("local");
    let mut session = Session::capture(&tabs);
    let key = session
        .remember(tabs.current(), true, Default::default(), true)
        .unwrap();
    store_draft(dir.path(), key, ["lo", "cal"].into_iter()).unwrap();
    assert!(store_draft(dir.path(), key, ["partial"].into_iter()).is_err());
    let path = draft_path(dir.path(), key);
    assert_eq!(fs::read_to_string(&path).unwrap(), "local");
    fs::write(path, "damaged").unwrap();
    let result = session.recover(None, Some(dir.path()));
    assert_eq!(result.errors.len(), 1);
    assert_eq!(result.recovered, 0);
    let mut discarded = Session::capture(&tabs);
    assert!(
        discarded
            .remember(tabs.current(), true, Default::default(), false)
            .is_none()
    );
    assert!(discarded.tabs.is_empty());
}
#[test]
fn live_projection_covers_tail_beyond_two_megabytes() {
    let source = format!(
        "{}# Последний раздел\n",
        ("abc ".repeat(120) + "\n\n").repeat(4200)
    );
    let model = Preview::live(&source, &Default::default());
    assert!(!model.limited);
    assert_eq!(model.blocks.len(), 4201);
    assert_eq!(model.anchor(source.len() - 1), 4200);
    assert_eq!(model.blocks.last().unwrap().text, "Последний раздел");
}

#[test]
fn orphan_cleanup_only_removes_old_verified_unused_copies() {
    use std::time::{Duration, SystemTime};
    use texodus_core::session::{Session, clean_orphan_drafts, draft_path, store_draft};
    let temp = tempdir().unwrap();
    let root = temp.path();
    let old = SystemTime::now() - Duration::from_secs(8 * 86400);
    let age = |path: &Path| {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(old)
            .unwrap()
    };
    for text in ["active", "old", "new", "damaged"] {
        store_draft(root, hash(text), [text].into_iter()).unwrap();
        if text != "new" {
            age(&draft_path(root, hash(text)));
        }
    }
    let damaged = draft_path(root, hash("damaged"));
    fs::write(&damaged, "partial").unwrap();
    age(&damaged);
    let other = root.join("recovery/notes.md");
    fs::write(&other, "notes").unwrap();
    age(&other);
    #[cfg(unix)]
    std::os::unix::fs::symlink(&other, draft_path(root, hash("notes"))).unwrap();
    let manifest = root.join("session.json");
    assert!(clean_orphan_drafts(root).is_err());
    fs::write(&manifest, "{").unwrap();
    assert!(clean_orphan_drafts(root).is_err());
    let mut tabs = Tabs::new(());
    tabs.docs[0].change("active");
    let mut session = Session::capture(&tabs);
    session.remember(tabs.current(), true, Default::default(), true);
    session.store(&manifest).unwrap();
    assert_eq!(clean_orphan_drafts(root).unwrap(), 1);
    assert_eq!(clean_orphan_drafts(root).unwrap(), 0);
    assert!(!draft_path(root, hash("old")).exists());
    for text in ["active", "new", "damaged"] {
        assert!(draft_path(root, hash(text)).exists());
    }
    assert!(other.exists());
    #[cfg(unix)]
    assert!(draft_path(root, hash("notes")).is_symlink());
}

#[test]
fn damaged_session_retains_drafts_outside_cleanup() {
    use texodus_core::session::*;
    let dir = tempdir().unwrap();
    let root = dir.path();
    let path = root.join("session.json");
    let text = "🌍 черновик";
    let key = hash(text);
    store_draft(root, key, [text].into_iter()).unwrap();
    assert!(archive_invalid_session(root).unwrap().is_none());
    Session::default().store(&path).unwrap();
    assert!(archive_invalid_session(root).unwrap().is_none());
    fs::write(&path, b"{bad").unwrap();
    let archive = archive_invalid_session(root).unwrap().unwrap();
    Session::default().store(&path).unwrap();
    assert!(!draft_path(root, key).exists());
    assert_eq!(clean_orphan_drafts(root).unwrap(), 0);
    assert_eq!(fs::read(archive.join("session.json")).unwrap(), b"{bad");
    assert_eq!(fs::read_to_string(draft_path(&archive, key)).unwrap(), text);
}

#[test]
fn unreadable_manifest_blocks_replacement() {
    use texodus_core::session::*;
    let dir = tempdir().unwrap();
    let path = dir.path().join("session.json");
    fs::create_dir(&path).unwrap();
    assert!(archive_invalid_session(dir.path()).is_err());
    assert!(path.is_dir());
}
