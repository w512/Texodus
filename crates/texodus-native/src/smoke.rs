//! Exercise the real macOS window and capture only its rendered GPUI scene.
use super::*;
use std::fs;
use std::time::{Duration, Instant};

pub(super) struct PreviewCopy(pub String);
impl Global for PreviewCopy {}
/// Tops of the line numbers painted in the preview.
#[derive(Default)]
pub(super) struct PreviewLines(pub std::collections::BTreeMap<usize, Pixels>);
impl Global for PreviewLines {}
/// Replaces the system clipboard, which belongs to the user.
pub(super) struct TestClipboard(pub ClipboardItem);
impl Global for TestClipboard {}

pub(super) fn start(w: &mut Window, cx: &mut Context<Desk>) {
    // A failed check is an ordinary test failure, not a crash report for the user.
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        report(info);
        std::process::exit(101);
    }));
    cx.spawn_in(w, async move |this, cx| {
        macro_rules! pause {
            ($ms:expr) => {
                cx.background_executor()
                    .timer(Duration::from_millis($ms))
                    .await
            };
        }
        macro_rules! view {
            ($body:expr) => {
                this.update_in(cx, $body)
                    .expect("Window closed during smoke test")
            };
        }
        macro_rules! until {
            ($cond:expr) => {{
                let start = Instant::now();
                while !$cond {
                    assert!(
                        start.elapsed() < Duration::from_secs(6),
                        "timeout: {}",
                        stringify!($cond)
                    );
                    pause!(50);
                }
            }};
        }
        macro_rules! click {
            ($x:expr,$y:expr) => {{
                view!(|_,w,cx| w.defer(cx, move |w,cx|{
                    let position=point(px($x),px($y));
                    let button=MouseButton::Left;
                    w.dispatch_event(PlatformInput::MouseDown(MouseDownEvent{button,position,modifiers:Default::default(),click_count:1,first_mouse:false}),cx);
                    w.dispatch_event(PlatformInput::MouseUp(MouseUpEvent{button,position,modifiers:Default::default(),click_count:1}),cx);
                }));
                pause!(180);
            }};
        }
        macro_rules! key {
            ($name:expr) => {{
                let stroke=Keystroke::parse($name).unwrap();
                view!(|_, w, cx| w.defer(cx, move |w, cx| {
                    w.dispatch_keystroke(stroke, cx);
                }));
                pause!(160);
            }};
        }
        let root = PathBuf::from("target").join(format!("smoke-{}", std::process::id()));
        macro_rules! capture {
            ($name:expr) => {{
                pause!(450);
                let frame = view!(|_, w, _| w.render_to_image().unwrap());
                let png = root.join($name);
                cx.background_executor()
                    .spawn(async move { frame.save(png).unwrap() })
                    .await;
            }};
        }
        fs::create_dir(&root).unwrap();


        let profile_dir = view!(|d,_,_|d.profile.directory.clone());
        assert!(super::instance::lock(&profile_dir).is_err());
        let independent = root.join("independent");
        drop(super::instance::lock(&independent).unwrap());
        drop(super::instance::lock(&independent).unwrap());
        eprintln!("Profile lock / independent profile / reopen OK");
        if std::env::var_os("TEXODUS_SMOKE_FAILURES").is_some() {
            until!(view!(|d,_,_| !d.busy));
            let file = root.join("conflict.md");
            fs::write(&file,"on disk").unwrap();
            let (stamp,mut request) = view!(|d,_,_| {
                d.tabs.prepare(d.tabs.active,String::new(),Some(file.canonicalize().unwrap())).unwrap()
            });
            request.expected = Some(texodus_core::files::hash("on disk"));
            view!(|d,w,cx| {
                d.tabs.current().view.input.update(cx,|state,cx| {
                    state.replace_text_in_range(None,"new revision",w,cx);
                });
            });
            until!(view!(|d,_,_| !d.tabs.valid(stamp)));
            view!(|d,w,cx| {
                assert!(d.begin(cx));
                d.write(stamp,request,operations::After::Stay,w,cx);
                assert!(!d.busy && d.message.as_deref().unwrap().starts_with("Document changed"));
                assert!(d.tabs.current().unsaved());
            });
            assert_eq!(fs::read_to_string(file).unwrap(),"on disk");
            eprintln!("Stale overwrite rejected OK");

            let manifest = independent.join("session.json");
            fs::create_dir(&manifest).unwrap();
            let (profile,_events) = view!(|_,_,cx| profile::Profile::new(independent.clone(),cx));
            for expected in [false,true] {
                view!(|d,_,cx| profile.persist(d.prefs,&d.tabs,d.sidebar.snapshot(),&[],cx));
                assert_eq!(profile.flush().recv().await.unwrap(),expected);
                if !expected {
                    fs::remove_dir(&manifest).unwrap();
                    fs::write(&manifest,"broken").unwrap();
                    fs::create_dir(independent.join("recovery")).unwrap();
                    fs::write(independent.join("recovery/previous"),"old draft").unwrap();
                }
            }
            let archive = fs::read_dir(&independent).unwrap().flatten()
                .find(|e| e.file_name().to_string_lossy().starts_with("damaged-session-")).unwrap().path();
            assert_eq!(fs::read_to_string(archive.join("recovery/previous")).unwrap(),"old draft");
            let restored = texodus_core::session::Session::load(&manifest).unwrap();
            let key = restored.drafts().next().unwrap();
            assert_eq!(fs::read_to_string(texodus_core::session::draft_path(&independent,key)).unwrap(),"new revision");
            eprintln!("Checkpoint failure / retry / damaged session preservation OK");
            view!(|_,w,_| w.remove_window());
            return;
        }
        #[cfg(target_os = "macos")]
        if let Ok(count) = std::env::var("TEXODUS_SMOKE_STRESS") {
            fn rss() -> usize {
                let output = std::process::Command::new("/bin/ps")
                    .args(["-o", "rss=", "-p", &std::process::id().to_string()])
                    .output().unwrap();
                std::str::from_utf8(&output.stdout).unwrap().trim().parse().unwrap()
            }
            let path = root.join("large-100k.md");
            let original = fs::read_to_string("fixtures/large-100k.md").unwrap();
            fs::write(&path, &original).unwrap();
            eprintln!("cycle,loaded_kib,closed_kib");
            for cycle in 1..=count.parse::<usize>().unwrap() {
                view!(|d,w,cx| d.open(Some(path.clone()),w,cx));
                until!(view!(|d,_,_| {
                    let doc = d.tabs.current();
                    !d.busy && doc.disk.is_some() && doc.view.rendered == Some(doc.stamp)
                }));
                let (input,page) = view!(|d,_,cx|{
                    let pane = &d.tabs.current().view;
                    assert!(pane.input.read(cx).value().as_str() == original);
                    assert_eq!(pane.page.model.blocks.len(),40000);
                    pane.scroll.scroll_to(ListOffset{item_ix:39980,offset_in_item:px(0.)});
                    cx.notify();
                    (pane.input.downgrade(),std::sync::Arc::downgrade(&pane.page))
                });
                pause!(220);
                let loaded = rss();
                view!(|d,w,cx| d.run(Op::Close,w,cx));
                pause!(400);
                view!(|d,w,_|{
                    assert_eq!(d.tabs.docs.len(),1);
                    assert!(d.tabs.current().disk.is_none(), "close failed: {:?}",d.message);
                    if input.upgrade().is_some() || page.strong_count() > 0 {
                        eprintln!("cycle {cycle}: before refresh input={} page={} active={}",
                            input.upgrade().is_some(),page.strong_count(),w.is_window_active());
                        w.refresh();
                    }
                });
                until!(input.upgrade().is_none());
                until!(page.strong_count() == 0);
                eprintln!("{cycle},{loaded},{}",rss());
            }
            assert!(fs::read_to_string(path).unwrap() == original);
            eprintln!("Stress OK");
            view!(|_,w,_|w.remove_window());
            return;
        }

        if std::env::var_os("TEXODUS_SMOKE_ABOUT").is_some(){
            view!(|d,w,cx|d.run(Op::About,w,cx));
            let handle=view!(|d,_,_|d.about_window.unwrap());
            pause!(350);
            view!(|d,w,cx|d.run(Op::About,w,cx));
            assert_eq!(view!(|d,_,_|d.about_window.unwrap()),handle);
            for (file,y) in [("about.png",None),("license.png",Some(246.))] {
                if let Some(y)=y {
                    handle.update(cx,|_,w,cx|{
                        let position=point(px(65.),px(y));
                        let button=MouseButton::Left;
                        w.dispatch_event(PlatformInput::MouseDown(MouseDownEvent{button,position,modifiers:Default::default(),click_count:1,first_mouse:false}),cx);
                        w.dispatch_event(PlatformInput::MouseUp(MouseUpEvent{button,position,modifiers:Default::default(),click_count:1}),cx);
                    }).unwrap();
                }
                pause!(300);
                let frame=handle.update(cx,|_,w,_|w.render_to_image().unwrap()).unwrap();
                frame.save(root.join(file)).unwrap();
            }
            assert_ne!(fs::read(root.join("about.png")).unwrap(),fs::read(root.join("license.png")).unwrap());
            handle.update(cx,|_,w,cx|w.dispatch_keystroke(Keystroke::parse("cmd-w").unwrap(),cx)).unwrap();
            pause!(250);
            assert!(handle.update(cx,|_,_,_|()).is_err());
            eprintln!("About / reuse / license navigation / Cmd-W OK {}",root.display());
            view!(|_,w,_|w.remove_window());
            return;
        }
        if std::env::var_os("TEXODUS_SMOKE_CRASH").is_some(){
            let file=root.join("original.md");
            fs::write(&file,"original").unwrap();
            view!(|d,w,cx|d.open(Some(file.clone()),w,cx));
            until!(view!(|d,_,_|!d.busy));
            view!(|d,w,cx|{
                d.tabs.current().view.input.update(cx,|s,cx|s.replace_transaction(0..8,"edited",0..6,w,cx));
            });
            key!("cmd-n");
            view!(|d,w,cx|d.tabs.current().view.input.update(cx,|s,cx|s.replace_transaction(0..0,"🌍 черновик",5..13,w,cx)));
            pause!(20000);
            panic!("Expected forced termination by recovery check");
        }
        if std::env::var_os("TEXODUS_SMOKE_DIALOG").is_some(){
            view!(|d,w,cx|{
                d.run(Op::Dark,w,cx);
                d.tabs.current().view.input.update(cx,|s,cx|s.replace_text_in_range(None,"# Alpha",w,cx));
            });
            until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
            view!(|d,w,cx|d.project_dialog(root.canonicalize().unwrap(),project::Edit::File,w,cx));
            capture!("new-file-dialog.png");
            eprintln!("Dialog preview {}",root.display());
            view!(|_,w,_|w.remove_window());
            return;
        }
        eprintln!("Output {}", root.display());
        if std::env::var_os("TEXODUS_SMOKE_EDITOR_ONLY").is_none() {
        if std::env::var_os("TEXODUS_SMOKE_PROFILE_ONLY").is_none(){
        pause!(500);
        view!(|desk, _, cx| {
            let d = desk.tabs.current();
            eprintln!(
                "Initial rev {}, bytes {}, dirty {}",
                d.stamp.revision,
                d.view.input.read(cx).value().len(),
                d.dirty()
            );
        });
        for name in [
            "basic.md",
            "unicode.md",
            "unsupported.md",
            "large-10k.md",
            "large-100k.md",
            "long-line.md",
        ] {
            let path = root.join(name);
            let dir = root.clone();
            let expected = cx
                .background_executor()
                .spawn(async move {
                    let base = PathBuf::from("fixtures");
                    if name == "basic.md" {
                        fs::create_dir(dir.join("media")).unwrap();
                        for entry in fs::read_dir(base.join("media")).unwrap() {
                            let entry = entry.unwrap();
                            fs::copy(entry.path(), dir.join("media").join(entry.file_name()))
                                .unwrap();
                        }
                    }
                    let text = fs::read_to_string(base.join(name)).unwrap();
                    fs::write(dir.join(name), &text).unwrap();
                    text
                })
                .await;
            let start = Instant::now();
            view!(|desk, w, cx| desk.open(Some(path.clone()), w, cx));
            for _ in 0..400 {
                pause!(25);
                if view!(|desk, _, _| {
                    let doc = desk.tabs.current();
                    !desk.busy && doc.title() == name && doc.view.rendered == Some(doc.stamp)
                }) {
                    break;
                }
            }
            view!(|desk, _, cx| {
                let doc = desk.tabs.current();
                assert_eq!(doc.title(), name, "{:?}", desk.message);
                assert_eq!(doc.view.rendered, Some(doc.stamp));
                assert!(doc.view.input.read(cx).value().as_str() == expected);
                if name=="large-100k.md" {
                    assert_eq!(doc.view.page.model.blocks.len(),40000);
                    assert!(!doc.view.page.model.limited);
                }
                eprintln!(
                    "{name} model ready {:?}, {} blocks",
                    start.elapsed(),
                    doc.view.page.model.blocks.len()
                );
            });
            pause!(520);
            let frame = view!(|_, w, _| w.render_to_image().unwrap());
            let png = root.join(format!("{name}.png"));
            cx.background_executor()
                .spawn(async move { frame.save(png).unwrap() })
                .await;
            if name == "basic.md" {
                let original = view!(|desk, _, _| desk.tabs.active);
                for tab in ["unicode.md", "unsupported.md"] {
                    let other = root.join(tab);
                    fs::copy(PathBuf::from("fixtures").join(tab), &other).unwrap();
                    view!(|d, w, cx| d.open(Some(other.clone()), w, cx));
                    until!(view!(|d, _, _| !d.busy && d.tabs.current().title() == tab));
                }
                view!(|d, w, cx| d.activate(original, w, cx));
                until!(view!(
                    |d, _, _| d.tabs.current().view.rendered == Some(d.tabs.current().stamp)
                ));
                capture!("native.png");
                for layout in [Op::Editor,Op::Split,Op::Preview]{
                    view!(|d,w,cx|d.run(layout,w,cx));
                    let before=view!(|d,_,cx|(d.prefs,d.tabs.current().view.input.read(cx).scroll_offset(),d.tabs.current().view.scroll.logical_scroll_top()));
                    key!("cmd-shift-f");
                    assert!(view!(|d,w,_|d.writing.focus.is_some() && d.effective_layout()==Layout::Editor && !d.sidebar_visible(w)));
                    capture!("focus.png");
                    key!("cmd-shift-f");
                    pause!(350);
                    assert!(view!(|d,_,cx|d.writing.focus.is_none() && d.prefs==before.0 && d.tabs.current().view.input.read(cx).scroll_offset()==before.1));
                }
                key!("cmd-2");
                key!("cmd-f");
                for key in ["t","h","e"]{key!(key);}
                pause!(250);
                capture!("find.png");
                key!("enter");
                until!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).selected_value().as_str()=="the"));
                key!("escape");
                until!(view!(|d,w,cx|d.writing.search.is_none() && d.tabs.current().view.input.focus_handle(cx).is_focused(w)));
                key!("cmd-a");
                capture!("format-bar.png");
                until!(view!(|d,_,_|d.writing.format_bounds.is_some()));
                let button=view!(|d,_,_|{let b=d.writing.format_bounds.unwrap();point(b.left()+px(18.),b.top()+px(18.))});
                click!(f32::from(button.x),f32::from(button.y));
                until!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).value().as_str()==format!("**{expected}**")));
                key!("cmd-z");
                assert_eq!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).value().to_string()),expected);
                eprintln!("Focus from three layouts / find match selection / Escape / format Undo OK");
                key!("cmd-a");
                let selected=view!(|d,_,cx|d.tabs.current().view.input.read(cx).selected_range());
                assert!(!selected.is_empty());
                key!("cmd-k");
                until!(view!(|d,_,_|d.palette.is_some()));
                capture!("palette.png");
                key!("escape");
                until!(view!(|d,w,cx|d.palette.is_none() && d.tabs.current().view.input.focus_handle(cx).is_focused(w)));
                assert_eq!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).selected_range()),selected);
                key!("cmd-k");
                for key in ["b","o","l","d"]{key!(key);}
                key!("enter");
                until!(view!(|d,_,cx|d.palette.is_none() && d.tabs.current().view.input.read(cx).value().as_str()==format!("**{expected}**")));
                key!("cmd-k");
                for key in ["u","n","d","o"]{key!(key);}
                key!("enter");
                until!(view!(|d,_,cx|d.palette.is_none() && d.tabs.current().view.input.read(cx).value().as_str()==expected));
                key!("cmd-k");
                for key in ["t","h","e","m","e"]{key!(key);}
                key!("down");
                capture!("palette-themes.png");
                key!("enter");
                until!(view!(|d,_,_|d.palette.is_none() && d.prefs.theme==Appearance::Light));
                key!("cmd-k");
                for key in ["n","o","r","d"]{key!(key);}
                key!("enter");
                until!(view!(|d,_,_|d.palette.is_none() && d.prefs.scheme==texodus_core::settings::Scheme::Nord));
                key!("cmd-k");
                key!("x");key!("x");key!("x");key!("enter");
                assert!(view!(|d,_,_|d.palette.is_some()));
                click!(100.,320.);
                until!(view!(|d,_,_|d.palette.is_none()));
                view!(|d,w,cx|{
                    d.run(Op::Scheme(texodus_core::settings::Scheme::Native),w,cx);
                    d.run(Op::System,w,cx);
                    d.tabs.current().view.input.update(cx,|s,cx|s.set_cursor_position(gpui_component::input::Position::new(0,0),w,cx));
                });
                eprintln!("Palette / selection and focus / Bold and Undo / themes / empty results / outside click OK");
                view!(|_,w,cx| w.defer(cx, |w,cx|{
                    let button=MouseButton::Left;
                    let position=point(px(194.),px(27.));
                    w.dispatch_event(PlatformInput::MouseDown(MouseDownEvent{button,position,modifiers:Default::default(),click_count:1,first_mouse:false}),cx);
                    for x in [212.,255.,341.,383.]{
                        w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position:point(px(x),px(27.)),pressed_button:Some(button),modifiers:Default::default()}),cx);
                    }
                    w.dispatch_event(PlatformInput::MouseUp(MouseUpEvent{button,position:point(px(383.),px(27.)),modifiers:Default::default(),click_count:1}),cx);
                }));
                until!(view!(|d,_,_|d.tabs.docs[1].stamp.id==original));
                key!("cmd-alt-shift-left");
                until!(view!(|d,_,_|d.tabs.docs[0].stamp.id==original));
                eprintln!("Tab drag and keyboard move OK");
                key!("cmd-,");
                until!(view!(|d,_,_|d.settings_window.is_some()));
                pause!(450);
                let h=view!(|d,_,_|d.settings_window.unwrap());
                let frame=h.update(cx,|_,w,_|w.render_to_image().unwrap()).unwrap();
                let png=root.join("settings.png");
                cx.background_executor().spawn(async move{frame.save(png).unwrap()}).await;
                macro_rules! settings_click{
                    ($x:expr,$y:expr)=>{{
                        h.update(cx,|_,w,cx|{
                            let position=point(px($x),px($y));
                            let button=MouseButton::Left;
                            w.dispatch_event(PlatformInput::MouseDown(MouseDownEvent{button,position,modifiers:Default::default(),click_count:1,first_mouse:false}),cx);
                            w.dispatch_event(PlatformInput::MouseUp(MouseUpEvent{button,position,modifiers:Default::default(),click_count:1}),cx);
                        }).unwrap();
                        pause!(200);
                    }};
                }
                settings_click!(64.,27.);
                for key in ["n","o","r","d"]{
                    h.update(cx,|_,w,cx|{w.dispatch_keystroke(Keystroke::parse(key).unwrap(),cx);}).unwrap();
                }
                pause!(250);
                settings_click!(264.,86.);
                until!(view!(|d,_,_|d.prefs.scheme==texodus_core::settings::Scheme::Nord));
                capture!("nord.png");
                settings_click!(74.,76.);
                settings_click!(460.,390.);
                settings_click!(745.,36.);
                until!(view!(|d,w,cx|d.settings_window.unwrap()!=w.window_handle() && d.prefs.scheme==texodus_core::settings::Scheme::KitCatppuccin && cx.theme().is_dark()));
                capture!("catppuccin.png");
                settings_click!(80.,116.);
                let frame=h.update(cx,|_,w,_|w.render_to_image().unwrap()).unwrap();
                let png=root.join("typography.png");
                cx.background_executor().spawn(async move{frame.save(png).unwrap()}).await;
                let base=view!(|d,_,_|d.prefs.size);
                assert!(view!(|d,_,_|d.prefs.sync_font_size));
                settings_click!(756.,221.);
                until!(view!(|d,_,_|d.prefs.size==base+1 && d.prefs.preview_font_size()==base+1));
                settings_click!(655.,221.);
                until!(view!(|d,_,_|d.prefs.size==base));
                settings_click!(708.,267.);
                until!(view!(|d,_,_|!d.prefs.sync_font_size));
                settings_click!(756.,221.);
                until!(view!(|d,_,_|d.prefs.preview_font_size()==base+1 && d.prefs.size==base));
                settings_click!(752.,267.);
                until!(view!(|d,_,_|d.prefs.sync_font_size && d.prefs.preview_font_size()==base));
                settings_click!(74.,155.);
                settings_click!(690.,118.);
                for key in ["cmd-a","p","i","c","s","/"]{
                    h.update(cx,|_,w,cx|{w.dispatch_keystroke(Keystroke::parse(key).unwrap(),cx);}).unwrap();
                }
                pause!(250);
                // An invalid name is explained and not applied.
                assert_eq!(view!(|d,_,_|d.prefs.image_folder.as_str().to_owned()),"pics");
                let frame=h.update(cx,|_,w,_|w.render_to_image().unwrap()).unwrap();
                let png=root.join("files-settings.png");
                cx.background_executor().spawn(async move{frame.save(png).unwrap()}).await;
                for key in ["cmd-a","backspace"]{
                    h.update(cx,|_,w,cx|{w.dispatch_keystroke(Keystroke::parse(key).unwrap(),cx);}).unwrap();
                }
                until!(view!(|d,_,_|d.prefs.image_folder.as_str()=="assets"));
                eprintln!("Image folder setting OK");
                settings_click!(73.,76.);
                settings_click!(260.,85.);
                settings_click!(660.,36.);
                until!(view!(|d,_,_|d.prefs.scheme==texodus_core::settings::Scheme::Native && d.prefs.theme==Appearance::System));
                h.update(cx,|_,w,cx|{w.dispatch_keystroke(Keystroke::parse("cmd-w").unwrap(),cx);}).unwrap();
                pause!(250);
                assert!(h.update(cx,|_,_,_|()).is_err());
                view!(|d,w,cx|{
                    d.settings_window.take();
                    let prefs=d.prefs;
                    let stamp=d.tabs.current().stamp;
                    for family in themes::TEXODUS.iter().chain(themes::COMPONENT).chain([&themes::NATIVE]){
                        d.prefs.scheme=family.scheme;
                        for dark in [false,true]{
                            d.prefs.theme=if dark{Appearance::Dark}else{Appearance::Light};
                            d.theme(w,cx);
                            assert_eq!(cx.theme().is_dark(),dark);
                            assert_eq!(cx.theme().highlight_theme.appearance.is_dark(),dark);
                        }
                    }
                    assert_eq!(stamp,d.tabs.current().stamp);
                    d.prefs=prefs;
                    d.theme(w,cx);
                });
                eprintln!("Settings search / Nord / Catppuccin / linked and independent font sizes / 21 light-dark pairs OK");
                click!(97.,27.); // sidebar toggle in the title bar
                until!(view!(|d, w, _| d.sidebar_visible(w)));
                view!(|d, _, _| {
                    let (_, idx) = d.tabs.current().view.index.as_ref().unwrap();
                    assert_eq!((idx.words, idx.headings.len()), (106, 6));
                });
                capture!("native-pro.png");
                view!(|d,w,cx|d.select_entry(root.join("unicode.md").canonicalize().unwrap(),false,w,cx));
                until!(view!(|d,_,_|d.tabs.current().title()=="unicode.md" && d.tabs.docs.len()==3));
                view!(|d,w,cx|d.select_entry(root.join("basic.md").canonicalize().unwrap(),false,w,cx));
                until!(view!(|d,_,_|d.tabs.active==original && d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
                pause!(180);
                view!(|d,w,cx|d.jump(d.tabs.current().stamp,3,w,cx));
                until!(view!(|d, _, cx| d
                    .tabs
                    .current()
                    .view
                    .input
                    .read(cx)
                    .cursor_position()
                    .line
                    == 30));
                view!(|d, w, cx| d.run(Op::Dark, w, cx));
                capture!("native-pro-dark.png");
                assert!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).visible_row_range().is_some_and(|r|r.contains(&30))));
                eprintln!(
                    "Outline preview anchor {}",
                    view!(|d, _, _| d.tabs.current().view.scroll.logical_scroll_top().item_ix)
                );
                assert!(view!(|d,_,_|d.tabs.current().view.scroll.logical_scroll_top().item_ix>0));
                click!(1151.,26.); // overflow menu
                capture!("native-menu.png");
                click!(1040.,62.);
                until!(view!(|d,_,_|d.palette.is_some()));
                for key in ["s","y","n","c"] {key!(key);}
                click!(458.,151.);
                until!(view!(|d,_,_|d.palette.is_none() && !d.prefs.sync));
                view!(|d,w,cx|d.run(Op::Sync,w,cx));
                key!("cmd-3");
                key!("cmd-k");
                for key in ["s","p","l","i","t"] {key!(key);}
                key!("enter");
                until!(view!(|d,_,_|d.palette.is_none() && d.prefs.layout==Layout::Split));
                eprintln!("Overflow menu / mouse execution / palette from Preview OK");
                // The whole menu fits this window, and its submenus open beside it.
                click!(1151.,26.);
                for (name,y) in [("export",408.),("format",556.),("sidebar",584.),("appearance",612.)]{
                    view!(|_,w,cx| w.defer(cx, move |w,cx|{
                        w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position:point(px(1020.),px(y)),pressed_button:None,modifiers:Default::default()}),cx);
                    }));
                    capture!(format!("submenu-{name}.png"));
                }
                let base=view!(|d,_,_|d.prefs.size);
                click!(900.,612.); // Larger Text
                until!(view!(|d,_,_|d.prefs.size==base+1));
                view!(|d,w,cx|d.run(Op::Smaller,w,cx));
                eprintln!("Submenus of the overflow menu OK");
                view!(|_, w, _| w.resize(size(px(760.), px(600.))));
                until!(view!(|d, w, _| !d.sidebar_visible(w)));
                key!("cmd-alt-s");
                until!(view!(|d, w, _| d.sidebar_visible(w)));
                capture!("native-overlay.png");
                view!(|d, w, cx| d.jump(d.tabs.current().stamp, 1, w, cx));
                assert!(!view!(|d, w, _| d.sidebar_visible(w)));
                view!(|_, w, _| w.resize(size(px(1180.), px(780.))));
                until!(view!(|d, w, _| d.sidebar_visible(w)));
                view!(|d, w, cx| {
                    d.jump(d.tabs.current().stamp, 0, w, cx);
                    d.run(Op::Sidebar, w, cx);
                });
                key!("cmd-alt-right");
                key!("cmd-w");
                key!("cmd-w");
                assert_eq!(view!(|d, _, _| d.tabs.active), original);
                key!("cmd-shift-t");
                until!(view!(|d,_,_|!d.busy && d.tabs.docs.len()==2));
                key!("cmd-shift-p");
                assert!(view!(|d,_,_|d.tabs.docs[0].pinned&&d.tabs.current().pinned));
                key!("cmd-w");
                key!("cmd-shift-t");
                until!(view!(|d,_,_|!d.busy && d.tabs.docs.len()==2 && d.tabs.current().pinned));
                key!("cmd-w");
                assert_eq!(view!(|d, _, _| d.tabs.active), original);
                eprintln!("Pin and reopen twice OK");
                eprintln!("Native tabs / Pro sidebar / Workspace clicks / heading jump / narrow overlay / word count OK");
                view!(|desk, w, cx| {
                    desk.run(Op::Dark, w, cx);
                    w.defer(cx,|w,cx|{
                        w.dispatch_event(PlatformInput::ScrollWheel(ScrollWheelEvent{
                            position:point(px(400.),px(400.)),
                            delta:ScrollDelta::Pixels(point(px(0.),px(-775.))),
                            touch_phase:TouchPhase::Moved,..Default::default()
                        }),cx);
                    });
                });
                pause!(750);
                let frame = view!(|_, w, _| w.render_to_image().unwrap());
                let png = root.join("scrolled.png");
                cx.background_executor()
                    .spawn(async move { frame.save(png).unwrap() })
                    .await;
                let top = view!(|desk, _, _| desk
                    .tabs
                    .current()
                    .view
                    .scroll
                    .logical_scroll_top()
                    .item_ix);
                eprintln!("Preview anchor after scrolling: {top}");
                assert!(top > 0);
                let scroll_before=view!(|d,_,cx|(d.tabs.current().view.input.read(cx).scroll_offset(),d.tabs.current().view.scroll.logical_scroll_top()));
                key!("cmd-shift-f");
                key!("escape");
                pause!(350);
                assert!(view!(|d,_,cx|d.writing.focus.is_none() && d.tabs.current().view.input.read(cx).scroll_offset()==scroll_before.0));
                assert_eq!(view!(|d,_,_|d.tabs.current().view.scroll.logical_scroll_top().item_ix),scroll_before.1.item_ix);
                eprintln!("Focus / Escape restored nonzero scroll in both panes OK");
                let before=view!(|desk,_,cx|desk.tabs.current().view.input.read(cx).scroll_offset());
                view!(|desk,w,cx|desk.run(Op::Light,w,cx));
                pause!(250);
                let after=view!(|desk,_,cx|desk.tabs.current().view.input.read(cx).scroll_offset());
                assert_eq!(before,after);
                assert_eq!(top,view!(|desk,_,_|desk.tabs.current().view.scroll.logical_scroll_top().item_ix));
                eprintln!("Editor and preview retained scroll after theme change OK");
                key!("cmd-1");
                until!(view!(|desk, _, _| desk.prefs.layout == Layout::Editor));
                key!("cmd-3");
                until!(view!(|desk, _, _| desk.prefs.layout == Layout::Preview));
                key!("cmd-2");
                until!(view!(|desk, _, _| desk.prefs.layout == Layout::Split));
                view!(|desk, w, cx| desk.run(Op::Light, w, cx));
            }
            if name == "unicode.md" {
                key!("cmd-f");
                view!(|d,w,cx|d.writing.search.as_ref().unwrap().input.update(cx,|s,cx|s.replace_text_in_range(None,"👩🏽‍💻",w,cx)));
                pause!(300);
                key!("enter");
                until!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).selected_value().as_str()=="👩🏽‍💻"));
                key!("escape");
                view!(|d,w,cx|d.tabs.current().view.input.update(cx,|s,cx|s.set_cursor_position(gpui_component::input::Position::new(0,0),w,cx)));
                eprintln!("Search Unicode grapheme without text changes OK");
                view!(|_,w,_|w.resize(size(px(760.),px(530.))));
                for _ in 0..9{key!("cmd-n");}
                key!("cmd-alt-right");
                until!(view!(|d,_,_|d.tabs.docs.len()==10 && d.tabs.current().title()=="unicode.md"));
                key!("cmd-b");
                let edited = format!("****{expected}");
                assert!(view!(|desk, _, cx| desk
                    .tabs
                    .current()
                    .view
                    .input
                    .read(cx)
                    .value()
                    .as_str()
                    == edited));
                key!("cmd-a");
                let selection=view!(|d,_,cx|d.tabs.current().view.input.read(cx).selected_range());
                assert!(!selection.is_empty());
                view!(|d,w,cx|d.run(Op::Dark,w,cx));
                key!("cmd-3");
                key!("cmd-2");
                assert_eq!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).selected_range()),selection);
                key!("cmd-z");
                assert!(view!(|desk, _, cx| !desk.tabs.current().dirty()
                    && desk.tabs.current().view.input.read(cx).value().as_str()
                        == expected));
                key!("cmd-shift-z");
                assert!(view!(|desk, _, _| desk.tabs.current().dirty()));
                key!("cmd-s");
                for _ in 0..100 {
                    if !view!(|desk, _, _| desk.busy) {
                        break;
                    }
                    pause!(20);
                }
                assert_eq!(fs::read_to_string(&path).unwrap(), edited);
                assert!(!view!(|desk, _, _| desk.tabs.current().dirty()));
                key!("cmd-alt-right");
                for _ in 0..9{
                    key!("cmd-w");
                }
                view!(|_,w,_|w.resize(size(px(1180.),px(780.))));
                eprintln!("10 tabs in narrow window / selection across theme and layout / keyboard save OK");
                key!("cmd-n");
                assert_eq!(view!(|desk, _, _| desk.tabs.docs.len()), 2);
                key!("cmd-w");
                assert_eq!(view!(|desk, _, _| desk.tabs.docs.len()), 1);
                eprintln!("Format / undo / redo / save / tabs OK");
            }
            key!("cmd-w");
            assert!(view!(|desk, _, _| desk.tabs.current().disk.is_none()));
        }
        }
        use texodus_core::{session::Session, sync::External};
        let watched = root.join("watched.md");
        fs::write(&watched, "original").unwrap();
        view!(|desk, w, cx| desk.open(Some(watched.clone()), w, cx));
        until!(view!(
            |desk, _, _| !desk.busy && desk.tabs.current().title() == "watched.md"
        ));
        pause!(250);
        view!(|desk, w, cx| {
            desk.run(Op::AutoSave, w, cx);
            desk.tabs.current().view.input.update(cx, |state, cx| {
                state.replace_and_mark_text_in_range(None, "に", Some(1..1), w, cx);
                assert!(state.marked_text_range(w, cx).is_some());
            });
        });
        pause!(1750);
        assert_eq!(fs::read_to_string(&watched).unwrap(), "original");
        view!(
            |desk, w, cx| desk.tabs.current().view.input.update(cx, |state, cx| {
                state.replace_text_in_range(None, "日本語👩‍💻", w, cx);
                assert!(state.marked_text_range(w, cx).is_none());
            })
        );
        key!("cmd-n");
        assert_eq!(fs::read_to_string(&watched).unwrap(), "original");
        until!(fs::read_to_string(&watched).unwrap() == "日本語👩‍💻original");
        assert!(view!(|desk, _, _| desk.tabs.current().disk.is_none()));
        pause!(180);
        key!("cmd-w");
        eprintln!("Marked input / commit / Auto Save in inactive tab OK");
        key!("cmd-a");
        key!("cmd-b");
        view!(|desk, w, cx| desk.run(Op::AutoSave, w, cx));
        pause!(1700);
        assert!(view!(|desk, _, cx| desk
            .tabs
            .current()
            .view
            .input
            .read(cx)
            .value()
            .as_str()
            == "**日本語👩‍💻original**"));
        assert_eq!(fs::read_to_string(&watched).unwrap(), "日本語👩‍💻original");
        key!("cmd-z");
        until!(view!(|desk, _, _| !desk.tabs.current().dirty()));
        view!(|desk, w, cx| desk.run(Op::AutoSave, w, cx));
        eprintln!("Unicode selection / timer cancellation / undo OK");

        let temp = root.join("replace.tmp");
        fs::write(&temp, "external").unwrap();
        fs::rename(&temp, &watched).unwrap();
        until!(view!(|desk, _, cx| desk
            .tabs
            .current()
            .view
            .input
            .read(cx)
            .value()
            .as_str()
            == "external"
            && !desk.tabs.current().unsaved()));
        key!("cmd-a");
        key!("cmd-b");
        fs::write(&watched, "remote").unwrap();
        until!(view!(
            |desk, _, _| desk.tabs.current().external == Some(External::Changed)
        ));
        pause!(1850);
        assert_eq!(fs::read_to_string(&watched).unwrap(), "remote");
        assert!(view!(|desk, _, cx| desk
            .tabs
            .current()
            .view
            .input
            .read(cx)
            .value()
            .as_str()
            == "**external**"));
        let frame = view!(|_, w, _| w.render_to_image().unwrap());
        let png = root.join("conflict.png");
        cx.background_executor()
            .spawn(async move { frame.save(png).unwrap() })
            .await;
        fs::write(&watched, "external").unwrap();
        until!(view!(|desk, _, _| desk.tabs.current().external.is_none()));
        key!("cmd-z");
        until!(view!(|desk, _, _| !desk.tabs.current().dirty()));
        fs::remove_file(&watched).unwrap();
        until!(view!(
            |desk, _, _| desk.tabs.current().external == Some(External::Missing)
        ));
        fs::write(&watched, "recreated").unwrap();
        until!(view!(|desk, _, cx| desk
            .tabs
            .current()
            .view
            .input
            .read(cx)
            .value()
            .as_str()
            == "recreated"
            && !desk.tabs.current().unsaved()));
        eprintln!("Atomic rename / conflict / disk restored / undo / delete and recreate OK");
        let (dir, ack) = view!(|desk, _, _| (desk.profile.directory.clone(), desk.profile.flush()));
        ack.recv().await.unwrap();
        assert_eq!(
            Session::load(&dir.join("session.json")).unwrap().active,
            Some(watched.canonicalize().unwrap())
        );
        assert!(Settings::load(&dir.join("settings.json")).0.auto_save);
        // An open project is restored as is, unlike the folder of the current document.
        let shown = view!(|desk, _, cx| {
            desk.sidebar.root = watched.canonicalize().unwrap().parent().map(PathBuf::from);
            desk.sidebar.pinned = true;
            desk.persist(cx);
            std::mem::replace(&mut desk.prefs.sidebar, true)
        });
        // Let the new folder watcher report earlier changes first.
        pause!(1000);
        view!(|desk, _, _| desk.profile.flush()).recv().await.unwrap();
        view!(|desk, w, cx| {
            assert!(desk.sidebar_visible(w) && desk.prefs.show_workspace);
            desk.tabs = Tabs::new(Pane::new("", w, cx));
            desk.restore(None, w, cx);
        });
        until!(view!(|desk, _, _| !desk.busy));
        // It is listed without waiting for a change in the folder.
        let listed = watched.canonicalize().unwrap();
        until!(view!(|desk, _, _| desk.sidebar.files.iter().any(|e| e.path == listed)));
        view!(|desk, _, cx| {
            desk.prefs.sidebar = shown;
            desk.sidebar.pinned = false;
            desk.persist(cx);
        });
        eprintln!("Restored project is listed at once OK");
        assert!(view!(|desk, _, cx| desk
            .tabs
            .current()
            .view
            .input
            .read(cx)
            .value()
            .as_str()
            == "recreated"));
        view!(|desk, w, cx| {
            desk.tabs = Tabs::new(Pane::new("", w, cx));
            desk.restore(None, w, cx);
            desk.tabs.current().view.input.update(cx, |state, cx| {
                state.replace_text_in_range(None, "typed during startup", w, cx);
            });
        });
        until!(view!(|desk, _, _| !desk.busy));
        view!(|desk, _, cx| {
            assert_eq!(desk.tabs.docs.len(), 2);
            let d = desk.tabs.current();
            assert!(d.dirty() && d.disk.is_none());
            assert_eq!(
                d.view.input.read(cx).value().as_str(),
                "typed during startup"
            );
        });
        eprintln!("Typing during restore preserved focus and text OK");
        view!(|desk, w, cx| desk.run(Op::Restore, w, cx));
        view!(|desk, _, _| desk.profile.flush())
            .recv()
            .await
            .unwrap();
        assert!(Session::load(&dir.join("session.json")).unwrap().paths.is_empty());

        eprintln!("Profile flush / restore / opt-out OK");
        view!(|d,w,cx| {
            d.tabs.current().view.input.update(cx,|s,cx|{
                s.replace_transaction(0..s.text().len(),"🌍 черновик",5..13,w,cx);
            });
        });
        pause!(1100);
        view!(|d,_,_|d.profile.flush()).recv().await.unwrap();
        let checkpoint=Session::load(&dir.join("session.json")).unwrap();
        assert_eq!(checkpoint.drafts().count(),1);
        let copy=texodus_core::session::draft_path(&dir,checkpoint.drafts().next().unwrap());
        assert_eq!(fs::read_to_string(&copy).unwrap(),"🌍 черновик");
        view!(|d,w,cx|{d.tabs=Tabs::new(Pane::new("",w,cx));d.restore(None,w,cx);});
        until!(view!(|d,_,_|!d.busy));
        view!(|d,_,cx|{
            let doc=d.tabs.current();
            assert!(doc.dirty()&&doc.disk.is_none());
            assert_eq!(doc.view.input.read(cx).selected_range(),5..13);
            assert_eq!(doc.view.input.read(cx).value().as_str(),"🌍 черновик");
        });
        view!(|d,w,cx|{
            d.tabs.close(d.tabs.active,||Pane::new("",w,cx));
            d.activate(d.tabs.active,w,cx);
        });
        view!(|d,_,_|d.profile.flush()).recv().await.unwrap();
        assert!(!copy.exists());
        eprintln!("Recovery timer / Unicode selection / restore disabled / discard cleanup OK");

        let long="🌍 черновик\n\n".repeat(150);
        view!(|d,w,cx|{
            d.prefs.sync=false;
            d.tabs.current().view.input.update(cx,|s,cx|s.replace_transaction(0..0,&long,5..13,w,cx));
        });
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        pause!(200);
        view!(|d,_,cx|{
            let pane=&d.tabs.current().view;
            pane.input.update(cx,|s,cx|s.set_scroll_offset(point(px(0.),px(-600.)),cx));
            pane.scroll.scroll_to(ListOffset{item_ix:40,offset_in_item:px(4.)});
            cx.notify();
        });
        pause!(400);
        let saved_position=view!(|d,_,cx|{
            let pos=d.tabs.current().view.position(cx);
            assert!(pos.y < -400 && pos.block>20,"{pos:?}");
            d.persist(cx); pos
        });
        view!(|d,_,_|d.profile.flush()).recv().await.unwrap();
        view!(|d,w,cx|{d.tabs=Tabs::new(Pane::new("",w,cx));d.restore(None,w,cx);});
        until!(view!(|d,_,_|!d.busy&&d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        pause!(400);
        view!(|d,w,cx|{
            assert_eq!(d.tabs.current().view.position(cx),saved_position);
            d.tabs=Tabs::new(Pane::new("",w,cx));d.prefs.sync=true;d.activate(d.tabs.active,w,cx);
        });
        eprintln!("Restored nonzero scroll in both panes and offscreen selection OK");
        if std::env::var_os("TEXODUS_SMOKE_PROFILE_ONLY").is_some(){view!(|_,w,_|w.remove_window());return;}
        let project_root=root.join("workspace").canonicalize().unwrap_or(root.join("workspace"));
        fs::create_dir(&project_root).unwrap();
        let project_root=project_root.canonicalize().unwrap();
        fs::create_dir(project_root.join("nested")).unwrap();
        let alpha=project_root.join("alpha.md");
        let beta=project_root.join("nested/beta.md");
        fs::write(&alpha,"# Alpha").unwrap();
        fs::write(&beta,"# Beta").unwrap();
        view!(|d,w,cx|{
            let previous=d.prefs;d.prefs.auto_save=false;d.prefs.restore_session=true;d.changed(previous,w,cx);
            d.set_project(project_root.clone(),w,cx);
            d.open(Some(alpha.clone()),w,cx);
        });
        until!(view!(|d,_,_|!d.busy&&d.tabs.current().title()=="alpha.md"));
        let alpha_id=view!(|d,_,_|d.tabs.active);
        view!(|d,w,cx|{
            d.tabs.current().view.input.update(cx,|s,cx|s.replace_text_in_range(None,"local ",w,cx));
            d.change_files(project::Change::Move(alpha.clone(),project_root.join("nested/renamed.md")),w,cx);
        });
        until!(view!(|d,_,_|!d.busy&&d.tabs.current().title()=="renamed.md"));
        assert!(!alpha.exists());
        assert_eq!(fs::read_to_string(project_root.join("nested/renamed.md")).unwrap(),"# Alpha");
        assert!(view!(|d,_,cx|d.tabs.active==alpha_id&&d.tabs.current().dirty()&&d.tabs.current().view.input.read(cx).value().as_str()=="local # Alpha"));
        key!("cmd-z");
        until!(view!(|d,_,_|!d.tabs.current().dirty()));
        view!(|d,w,cx|d.change_files(project::Change::Create(project_root.clone(),"new.md".into(),false),w,cx));
        until!(view!(|d,_,_|!d.busy&&d.tabs.current().title()=="new.md"));
        let external_file=project_root.join("external.md");
        fs::write(&external_file,"external").unwrap();
        until!(view!(|d,_,_|d.sidebar.files.iter().any(|e|e.path==external_file)));
        key!("cmd-p");
        for key in ["r","n","m","d"]{key!(key);}
        capture!("quick-open.png");
        key!("enter");
        until!(view!(|d,_,_|!d.busy&&d.tabs.active==alpha_id));
        view!(|d,w,cx|d.select_entry(project_root.join("nested"),true,w,cx));
        until!(view!(|d,_,_|d.sidebar.files.iter().any(|e|e.path==project_root.join("nested/renamed.md"))));
        let positions=view!(|d,_,_|{
            let source=d.sidebar.files.iter().position(|e|e.path==project_root.join("new.md")).unwrap();
            let target=d.sidebar.files.iter().position(|e|e.path==project_root.join("nested")).unwrap();
            (point(px(95.),px(109.+source as f32*29.)),point(px(95.),px(109.+target as f32*29.)))
        });
        view!(|_,w,cx|w.defer(cx,move|w,cx|{
            let button=MouseButton::Left;
            w.dispatch_event(PlatformInput::MouseDown(MouseDownEvent{button,position:positions.0,modifiers:Default::default(),click_count:1,first_mouse:false}),cx);
            for position in [positions.0-point(px(0.),px(12.)),positions.0-point(px(0.),px(25.)),positions.1]{
                w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position,pressed_button:Some(button),modifiers:Default::default()}),cx);
            }
            w.dispatch_event(PlatformInput::MouseUp(MouseUpEvent{button,position:positions.1,modifiers:Default::default(),click_count:1}),cx);
        }));
        until!(view!(|d,_,_|!d.busy&&project_root.join("nested/new.md").exists()));
        assert!(!project_root.join("new.md").exists());
        view!(|_,w,cx|w.defer(cx,|w,cx|{
            let button=MouseButton::Right;let position=point(px(70.),px(109.));
            w.dispatch_event(PlatformInput::MouseDown(MouseDownEvent{button,position,modifiers:Default::default(),click_count:1,first_mouse:false}),cx);
            w.dispatch_event(PlatformInput::MouseUp(MouseUpEvent{button,position,modifiers:Default::default(),click_count:1}),cx);
        }));
        capture!("workspace-menu.png");
        key!("escape");
        view!(|d,w,cx|d.project_dialog(project_root.clone(),project::Edit::File,w,cx));
        capture!("new-file-dialog.png");
        for key in ["d","i","a","l","o","g"]{key!(key);}
        key!("enter");
        until!(view!(|d,_,_|!d.busy&&project_root.join("dialog.md").exists()));
        view!(|d,w,cx|d.activate(alpha_id,w,cx));
        eprintln!("File tree drag/drop / context menu / name dialog OK");
        let (other,other_window)=view!(|d,_,cx|{
            windows::new(d.prefs,cx);
            windows::handles(cx).last().unwrap().clone()
        });
        macro_rules! other{
            ($body:expr)=>{other_window.update(cx,|_,w,cx|other.update(cx,|d,cx|($body)(d,w,cx)).unwrap()).unwrap()};
        }
        until!(!other!(|d:&mut Desk,_:&mut Window,_:&mut Context<Desk>|d.busy));
        other!(|d:&mut Desk,w:&mut Window,cx:&mut Context<Desk>|d.open(Some(project_root.join("nested/renamed.md")),w,cx));
        until!(!other!(|d:&mut Desk,_:&mut Window,_:&mut Context<Desk>|d.busy));
        assert!(other!(|d:&mut Desk,_:&mut Window,_:&mut Context<Desk>|d.tabs.current().disk.is_none()));
        other!(|d:&mut Desk,w:&mut Window,cx:&mut Context<Desk>|{
            d.set_project(project_root.clone(),w,cx);
            d.open(Some(beta.clone()),w,cx)
        });
        until!(!other!(|d:&mut Desk,_:&mut Window,_:&mut Context<Desk>|d.busy));
        // Search the project: unsaved edits, another file and Preview Only.
        let deep=project_root.join("deep.md");
        fs::write(&deep,format!("# Deep\n\n{}\nunique наход42 here\n\n{}","Paragraph.\n\n".repeat(120),"Tail.\n\n".repeat(60))).unwrap();
        view!(|d,w,cx|{
            d.tabs.current().view.input.update(cx,|s,cx|{s.set_selection(0..0,w,cx);s.replace_text_in_range(None,"наход42 ",w,cx)});
        });
        until!(view!(|d,_,_|d.tabs.current().dirty()));
        key!("cmd-alt-shift-f");
        view!(|d,w,cx|{
            d.finder.as_ref().unwrap().input.update(cx,|s,cx|s.set_value("НАХОД42",w,cx));
            d.search_project(w,cx);
        });
        until!(view!(|d,_,_|d.finder.as_ref().is_some_and(|f|!f.searching&&f.matches()==2)));
        capture!("project-search.png");
        key!("down");key!("enter");
        until!(view!(|d,_,cx|!d.busy&&d.tabs.current().title()=="deep.md"&&d.tabs.current().view.input.read(cx).selected_value().as_str()=="наход42"));
        until!(view!(|d,_,cx|{let s=d.tabs.current().view.input.read(cx);s.range_to_bounds(&s.selected_range()).is_some()}));
        // The preview follows once it is ready.
        until!(view!(|d,_,_|d.tabs.current().view.scroll.logical_scroll_top().item_ix>20));
        capture!("project-search-open.png");
        view!(|d,w,cx|d.run(Op::Preview,w,cx));
        view!(|d,w,cx|{d.tabs.current().view.scroll.scroll_to(ListOffset{item_ix:0,offset_in_item:px(0.)});let ix=d.finder.as_ref().unwrap().selected.unwrap();d.open_match(ix,w,cx)});
        until!(view!(|d,_,_|d.tabs.current().view.scroll.logical_scroll_top().item_ix>20));
        assert!(view!(|d,_,_|d.effective_layout()==Layout::Preview));
        view!(|d,w,cx|d.run(Op::Editor,w,cx));
        key!("cmd-alt-shift-f");
        key!("escape");
        assert!(view!(|d,_,_|d.finder.is_none()));
        // Typing a query shows its first match and keeps the focus in the field.
        view!(|d,w,cx|d.tabs.current().view.input.update(cx,|s,cx|{s.set_selection(0..0,w,cx);s.set_scroll_offset(point(px(0.),px(0.)),cx)}));
        key!("cmd-f");
        macro_rules! found{($text:expr)=>{view!(|d,w,cx|{let s=d.writing.search.as_ref().unwrap();let i=d.tabs.current().view.input.read(cx);s.input.focus_handle(cx).is_focused(w)&&i.selected_value().as_str()==$text})}}
        for key in ["p","a"]{key!(key);}
        until!(found!("Pa"));
        let first=view!(|d,_,cx|d.tabs.current().view.input.read(cx).selected_range());
        key!("backspace");key!("backspace");
        until!(found!(""));
        for key in ["t","a","i","l"]{key!(key);}
        until!(found!("Tail"));
        until!(view!(|d,_,cx|{let s=d.tabs.current().view.input.read(cx);s.range_to_bounds(&s.selected_range()).is_some()}));
        // A corrected query starts over from the original place, Enter goes on from it.
        for _ in 0..4{key!("backspace");}
        for key in ["p","a"]{key!(key);}
        until!(found!("Pa")&&view!(|d,_,cx|d.tabs.current().view.input.read(cx).selected_range()==first));
        key!("enter");
        until!(found!("Pa")&&view!(|d,_,cx|d.tabs.current().view.input.read(cx).selected_range().start>first.start));
        key!("escape");
        // The preview follows too.
        view!(|d,w,cx|d.run(Op::Preview,w,cx));
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        view!(|d,_,cx|{d.tabs.current().view.scroll.scroll_to(ListOffset{item_ix:0,offset_in_item:px(0.)});cx.notify()});
        pause!(200);
        key!("cmd-f");
        view!(|d,w,cx|d.writing.search.as_ref().unwrap().input.update(cx,|s,cx|s.set_value("",w,cx)));
        for key in ["t","a","i","l"]{key!(key);}
        until!(view!(|d,_,_|{let s=d.writing.search.as_ref().unwrap();s.selected==Some(0)&&!s.reveal.get()&&d.tabs.current().view.scroll.logical_scroll_top().item_ix>20}));
        capture!("preview-typing.png");
        key!("escape");
        view!(|d,w,cx|d.run(Op::Editor,w,cx));
        // Find in the document also scrolls to a distant match.
        view!(|d,w,cx|d.tabs.current().view.input.update(cx,|s,cx|{s.set_selection(0..0,w,cx);s.set_scroll_offset(point(px(0.),px(0.)),cx)}));
        until!(!view!(|d,_,cx|{let s=d.tabs.current().view.input.read(cx);s.range_to_bounds(&(s.text().len()..s.text().len())).is_some()}));
        key!("cmd-f");
        view!(|d,w,cx|{
            d.writing.search.as_ref().unwrap().input.update(cx,|s,cx|s.set_value("Tail",w,cx));
            d.search_matches(w,cx);
        });
        until!(view!(|d,_,_|d.writing.search.as_ref().is_some_and(|s|!s.matches.is_empty())));
        key!("enter");
        until!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).selected_value().as_str()=="Tail"));
        until!(view!(|d,_,cx|{let s=d.tabs.current().view.input.read(cx);s.range_to_bounds(&s.selected_range()).is_some()}));
        key!("escape");
        view!(|d,w,cx|d.close(false,w,cx));
        until!(view!(|d,_,_|!d.busy&&d.tabs.current().title()!="deep.md"));
        view!(|d,w,cx|d.activate(alpha_id,w,cx));
        key!("cmd-z");
        until!(view!(|d,_,_|!d.tabs.current().dirty()));
        eprintln!("Project search / unsaved edits / open match / Preview Only / close OK");
        let notice=root.join("notice.md");
        fs::write(&notice,"one").unwrap();
        view!(|d,w,cx|d.open(Some(notice.clone()),w,cx));
        until!(view!(|d,_,_|!d.busy&&d.tabs.current().title()=="notice.md"));
        view!(|d,w,cx|{
            d.tabs.current().view.input.update(cx,|s,cx|s.replace_text_in_range(None,"more ",w,cx));
        });
        until!(view!(|d,_,_|d.tabs.current().dirty()));
        view!(|d,w,cx|{
            d.message=Some("Recovered".into());
            d.auto_save(d.tabs.active,w,cx);
        });
        until!(view!(|d,_,_|!d.busy));
        assert_eq!(fs::read_to_string(&notice).unwrap(),"more one");
        assert_eq!(view!(|d,_,_|d.message.take()).as_deref(),Some("Recovered"));
        view!(|d,w,cx|d.close(false,w,cx));
        until!(view!(|d,_,_|!d.busy&&d.tabs.current().title()!="notice.md"));
        view!(|d,w,cx|d.activate(alpha_id,w,cx));
        eprintln!("Auto Save keeps the current message OK");
        let png=fs::read(root.join("media/bands.png")).unwrap_or_else(|_|include_bytes!("../../../assets/icon-128.png").to_vec());
        view!(|d,w,cx|{d.tabs.blank(Pane::new("",w,cx));d.activate(d.tabs.active,w,cx);d.run(Op::Split,w,cx)});
        // The Save panel is native, so complete the save the way it does.
        let picture=root.join("pasted.md");
        view!(|d,w,cx|{
            assert!(d.begin(cx));
            d.pending_images=vec![images::Source::Data(png.clone())];
            let (stamp,request)=d.tabs.prepare(d.tabs.active,String::new(),Some(picture.clone())).unwrap();
            d.write(stamp,request,operations::After::Stay,w,cx);
        });
        until!(view!(|d,_,cx|!d.busy&&d.tabs.current().view.input.read(cx).value().as_str()=="![](assets/image.png)"));
        assert_eq!(fs::read(root.join("assets/image.png")).unwrap(),png);
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)&&d.tabs.current().view.page.image_key("assets/image.png").is_some()));
        capture!("pasted-image.png");
        key!("cmd-z");
        assert_eq!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).value().to_string()),"");
        view!(|d,w,cx|{
            cx.set_global(TestClipboard(ClipboardItem{entries:vec![ClipboardEntry::Image(gpui::Image::from_bytes(gpui::ImageFormat::Png,png.clone()))]}));
            d.document_focus(cx).focus(w,cx);
        });
        key!("cmd-v");
        until!(view!(|d,_,cx|!d.busy&&d.tabs.current().view.input.read(cx).value().as_str()=="![](assets/image.png)"));
        view!(|_,_,cx|{cx.remove_global::<TestClipboard>();});
        // Dropped images go under the pointer; the text after it stays.
        let dropped=root.join("Рисунок 1.png");
        fs::write(&dropped,&png).unwrap();
        view!(|d,w,cx|{
            d.tabs.current().view.input.update(cx,|s,cx|s.set_selection(0..0,w,cx));
            d.drop_files(std::slice::from_ref(&dropped),w,cx);
        });
        until!(view!(|d,_,cx|!d.busy&&d.tabs.current().view.input.read(cx).value().contains("![Рисунок 1](Рисунок%201.png)")));
        // An image next to text keeps its size, and a wide one fits the pane.
        let wide=image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(1600,400,image::Rgb([40,110,190])));
        wide.save(root.join("wide.png")).unwrap();
        let mixed="**Before**\n![](assets/image.png)\nAfter\n\nWords ![](wide.png) more words\n\nEnd";
        view!(|d,w,cx|d.tabs.current().view.input.update(cx,|s,cx|{let len=s.value().len();s.replace_transaction(0..len,mixed,0..0,w,cx)}));
        pause!(190);
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)&&d.tabs.current().view.page.image_loaded("wide.png")));
        until!(view!(|d,_,_|{
            let scroll=&d.tabs.current().view.scroll;
            let tall=|ix,from,to|scroll.bounds_for_item(ix).is_some_and(|b|b.size.height>px(from)&&b.size.height<px(to));
            tall(0,150.,300.)&&tall(1,100.,400.)
        }));
        capture!("mixed-images.png");
        view!(|d,w,cx|d.save(false,w,cx));
        until!(view!(|d,_,_|!d.busy&&!d.tabs.current().dirty()));
        view!(|d,w,cx|d.close(false,w,cx));
        until!(view!(|d,_,_|!d.busy&&d.tabs.current().title()!="pasted.md"));
        view!(|d,w,cx|{d.run(Op::Editor,w,cx);d.activate(alpha_id,w,cx)});
        eprintln!("Paste and drop images / new document / preview / Undo OK");
        // Quit must see a reload in progress, or it would wait forever for this window.
        other!(|d:&mut Desk,w:&mut Window,cx:&mut Context<Desk>|{
            assert!(!windows::any_busy(cx));
            d.reload(w,cx);
            assert!(windows::any_busy(cx));
        });
        until!(!other!(|d:&mut Desk,_:&mut Window,_:&mut Context<Desk>|d.busy));
        assert!(!view!(|_,_,cx|windows::any_busy(cx)));
        eprintln!("Reload blocks quit until finished OK");
        let before = fs::read(&beta).unwrap();
        view!(|d,w,cx|{
            assert!(d.begin(cx));
            let text = d.tabs.current().view.input.read(cx).text().to_string();
            let (stamp,request) = d.tabs.prepare(d.tabs.active,text,Some(beta.clone())).unwrap();
            d.write(stamp,request,operations::After::Stay,w,cx);
        });
        until!(view!(|d,_,_| !d.busy));
        view!(|d,_,_|{
            let doc = d.tabs.get_mut(d.tabs.active).unwrap();
            assert!(doc.save_error.take().unwrap().contains("open in another tab"));
        });
        assert_eq!(fs::read(&beta).unwrap(),before);
        eprintln!("Save As to a document in another window blocked OK");
        view!(|d,w,cx|d.change_files(project::Change::Move(project_root.join("nested"),project_root.join("archive")),w,cx));
        until!(view!(|d,_,_|!d.busy&&d.tabs.current().disk.as_ref().unwrap().path==project_root.join("archive/renamed.md")));
        until!(other!(|d:&mut Desk,_:&mut Window,_:&mut Context<Desk>|d.tabs.current().disk.as_ref().is_some_and(|f|f.path==project_root.join("archive/beta.md"))));
        let ack=view!(|d,_,_|d.profile.flush());ack.recv().await.unwrap();
        let stored=Session::load(&dir.join("session.json")).unwrap();
        assert_eq!(stored.workspace.root,Some(project_root.clone()));
        assert!(stored.workspace.recent.contains(&project_root.join("archive/renamed.md")));
        capture!("workspace.png");
        view!(|d,w,cx|d.change_files(project::Change::Trash(project_root.join("archive")),w,cx));
        until!(view!(|d,_,_|!d.busy&&!project_root.join("archive").exists()));
        assert!(view!(|d,_,cx|d.tabs.current().external==Some(External::Missing)&&d.tabs.current().view.input.read(cx).value().as_str()=="# Alpha"));
        until!(other!(|d:&mut Desk,_:&mut Window,_:&mut Context<Desk>|d.tabs.current().external==Some(External::Missing)));
        // Simulate Don't Save for the test-owned file that was moved to Trash.
        other!(|d:&mut Desk,w:&mut Window,cx:&mut Context<Desk>|{d.discard.push(d.tabs.current().stamp);d.close(true,w,cx)});
        until!(other_window.update(cx,|_,_,_|()).is_err());
        assert_eq!(view!(|_,_,cx|windows::handles(cx).len()),1);
        eprintln!("Workspace persistence / watcher / Quick Open / create / move dirty buffer and Undo / two windows / duplicate routing / directory move / Trash keeps buffers OK");

        }
        // 0.5.0: exercise document commands, real input hooks, async search and isolated undo.
        use texodus_core::markdown::Format as F;
        view!(|d,w,cx| {
            w.resize(size(px(1180.),px(780.)));
            d.run(Op::New,w,cx); d.run(Op::Editor,w,cx);
            let previous=d.prefs;
            d.prefs.sidebar=false;d.prefs.smart_typing=true;
            d.changed(previous,w,cx);
        });
        macro_rules! source {
            ($text:expr,$selection:expr) => {{
                let text=$text.to_string();let selection=$selection;
                view!(|d,w,cx|d.tabs.current().view.input.update(cx,|s,cx|{
                    let len=s.value().len();
                    s.replace_transaction(0..len,&text,selection,w,cx);
                }));
                pause!(190);
            }};
        }
        macro_rules! text {
            () => {view!(|d,_,cx|d.tabs.current().view.input.read(cx).value().to_string())};
        }
        let width_sample="# Границы колонки\n\nШирина меняется симметрично. Перенос строк обновляется сразу при перемещении мыши.\n\nВ редакторе и превью остаётся одна и та же ширина. Выбранный размер сохраняется в настройках.";
        source!(width_sample,0..0);
        macro_rules! edge_drag {
            ($from:expr,$to:expr,$count:expr)=>{edge_drag!($from,320.,$to,320.,$count)};
            ($from:expr,$y:expr,$to:expr,$end:expr,$count:expr)=>{{
                view!(|_,w,cx| w.defer(cx,move |w,cx|{
                    let button=MouseButton::Left;
                    let position=point(px($from),px($y));
                    w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position,pressed_button:None,modifiers:Default::default()}),cx);
                    w.dispatch_event(PlatformInput::MouseDown(MouseDownEvent{button,position,modifiers:Default::default(),click_count:$count,first_mouse:false}),cx);
                    w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position:point(px($to),px($end)),pressed_button:Some(button),modifiers:Default::default()}),cx);
                }));
                pause!(180);
            }};
        }
        macro_rules! release_edge {
            ($to:expr)=>{release_edge!($to,320.)};
            ($to:expr,$end:expr)=>{{
                view!(|_,w,cx| w.defer(cx,move |w,cx|{
                    w.dispatch_event(PlatformInput::MouseUp(MouseUpEvent{button:MouseButton::Left,position:point(px($to),px($end)),modifiers:Default::default(),click_count:1}),cx);
                }));
                pause!(180);
            }};
        }
        pause!(600);
        view!(|d,w,cx|d.run(Op::Sidebar,w,cx));
        pause!(180);
        let bounds=view!(|d,_,_|d.sidebar.section_bounds.unwrap());
        let mid=f32::from(bounds.center().y);
        edge_drag!(80.,mid,80.,mid+100.,1);
        assert!(view!(|d,_,_|d.workspace_share()>600 && d.prefs.workspace_share==500));
        key!("escape");
        release_edge!(80.,mid+100.);
        assert_eq!(view!(|d,_,_|d.workspace_share()),500);
        edge_drag!(80.,mid,80.,mid-100.,1);
        release_edge!(80.,mid-100.);
        let share=view!(|d,_,_|d.prefs.workspace_share);
        assert!((300..400).contains(&share));
        let (dir,ack)=view!(|d,_,_|(d.profile.directory.clone(),d.profile.flush()));
        ack.recv().await.unwrap();
        assert_eq!(Settings::load(&dir.join("settings.json")).0.workspace_share,share);
        capture!("sidebar-sections.png");
        view!(|d,w,cx|d.run(Op::Workspace,w,cx));
        pause!(120);
        assert!(view!(|d,w,_|d.sidebar_visible(w)&&!d.prefs.show_workspace&&d.prefs.show_outline));
        view!(|d,w,cx|d.run(Op::Outline,w,cx));
        assert!(!view!(|d,w,_|d.sidebar_visible(w)));
        view!(|d,w,cx|d.run(Op::Workspace,w,cx));
        assert!(view!(|d,w,_|d.sidebar_visible(w)&&d.prefs.show_workspace&&!d.prefs.show_outline));
        view!(|d,w,cx|d.run(Op::Outline,w,cx));
        pause!(180);
        assert_eq!(view!(|d,_,_|d.workspace_share()),share);
        edge_drag!(80.,mid-100.,80.,mid-100.,2);
        release_edge!(80.,mid-100.);
        assert_eq!(view!(|d,_,_|d.prefs.workspace_share),500);
        eprintln!("Sidebar sections / divider / cancellation / saved proportion / reset OK");
        edge_drag!(203.,303.,1);
        assert_eq!(view!(|d,w,_|d.sidebar_width(w)),px(303.));
        assert_eq!(view!(|d,_,_|d.prefs.sidebar_width),203);
        assert_eq!(view!(|d,_,_|d.column_width()),None);
        release_edge!(303.);
        let (dir,ack)=view!(|d,_,_|(d.profile.directory.clone(),d.profile.flush()));
        ack.recv().await.unwrap();
        assert_eq!(Settings::load(&dir.join("settings.json")).0.sidebar_width,303);
        view!(|d,w,cx|d.run(Op::Sidebar,w,cx));
        pause!(180);
        view!(|d,w,cx|d.run(Op::Sidebar,w,cx));
        pause!(180);
        assert_eq!(view!(|d,_,_|d.writing.editor_bounds.unwrap().left()),px(303.));
        edge_drag!(300.,800.,1);
        assert_eq!(view!(|d,w,_|d.sidebar_width(w)),px(600.));
        key!("escape");
        release_edge!(800.);
        assert_eq!(view!(|d,w,_|d.sidebar_width(w)),px(303.));
        view!(|_,w,_|w.resize(size(px(760.),px(600.))));
        until!(view!(|_,w,_|sidebar::narrow(w)));
        view!(|d,w,cx|d.run(Op::Sidebar,w,cx));
        pause!(200);
        edge_drag!(300.,50.,1);
        release_edge!(50.);
        assert_eq!(view!(|d,_,_|d.prefs.sidebar_width),160);
        capture!("sidebar-min.png");
        edge_drag!(157.,157.,2);
        release_edge!(157.);
        assert_eq!(view!(|d,_,_|d.prefs.sidebar_width),203);
        view!(|d,w,cx|{d.run(Op::Sidebar,w,cx);w.resize(size(px(1180.),px(780.)));});
        until!(view!(|_,w,_|!sidebar::narrow(w)));
        view!(|d,w,cx|d.run(Op::Sidebar,w,cx));
        pause!(300);
        eprintln!("Sidebar drag / persistence / hide and show / cancellation / overlay / reset OK");
        let frame=view!(|d,_,_|d.writing.editor_bounds.unwrap());
        let left=f32::from(frame.left())+8.;
        let extra=view!(|d,_,_|d.writing.panes.editor_extra());
        let target=left+(f32::from(frame.size.width-extra)-704.)/2.;
        edge_drag!(left,target,1);
        assert_eq!(view!(|d,_,_|d.column_width()),Some(px(704.)));
        assert_eq!(view!(|d,_,_|d.prefs.document_width),0);
        let first=width_sample.find("Ширина").unwrap();
        let last=width_sample.find("мыши").unwrap();
        assert!(view!(|d,_,cx|{
            let input=d.tabs.current().view.input.read(cx);
            input.range_to_bounds(&(first..first)).unwrap().top()<input.range_to_bounds(&(last..last)).unwrap().top()
        }));
        capture!("column-drag.png");
        release_edge!(target);
        assert_eq!(view!(|d,_,_|d.prefs.document_width),704);
        let (dir,ack)=view!(|d,_,_|(d.profile.directory.clone(),d.profile.flush()));
        ack.recv().await.unwrap();
        assert_eq!(Settings::load(&dir.join("settings.json")).0.document_width,704);
        let column=view!(|d,_,_|d.writing.editor_bounds.unwrap());
        let extra=view!(|d,_,_|d.writing.panes.editor_extra());
        assert_eq!(column.size.width,px(704.)+extra);
        assert_eq!(column.center().x,frame.center().x);
        let right=f32::from(column.right())+3.;
        edge_drag!(right,right-50.,1);
        assert_eq!(view!(|d,_,_|d.column_width()),Some(px(604.)));
        key!("escape");
        release_edge!(right-50.);
        assert_eq!(view!(|d,_,_|d.column_width()),Some(px(704.)));
        view!(|d,w,cx|d.run(Op::Preview,w,cx));
        pause!(250);
        // The columns differ by the width of their line numbers.
        let right=right-f32::from(extra-view!(|d,_,_|d.writing.panes.gutter))/2.;
        edge_drag!(right,right+40.,1);
        release_edge!(right+40.);
        assert_eq!(view!(|d,_,_|d.prefs.document_width),784);
        edge_drag!(right+40.,right+40.,2);
        release_edge!(right+40.);
        assert_eq!(view!(|d,_,_|d.prefs.document_width),0);
        view!(|d,w,cx|d.run(Op::Editor,w,cx));
        pause!(200);
        assert_eq!(text!(),width_sample);
        assert_eq!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).selected_range()),0..0);
        eprintln!("Column drag / live centered width / persistence / preview right edge / double click reset OK");
        macro_rules! wheel {
            ($x:expr,$y:expr,$delta:expr)=>{{
                view!(|_,w,cx|w.defer(cx,move|w,cx|{
                    let position=point(px($x),px($y));
                    w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position,pressed_button:None,modifiers:Default::default()}),cx);
                    w.dispatch_event(PlatformInput::ScrollWheel(ScrollWheelEvent{position,delta:ScrollDelta::Pixels(point(px(0.),px($delta))),touch_phase:TouchPhase::Moved,..Default::default()}),cx);
                }));
                pause!(650);
            }};
        }
        // A soft wrap shares a byte offset with the previous visual line's end.
        macro_rules! select_preview {
            ($from:expr,$to:expr) => {select_preview!($from,$to,104.)};
            ($from:expr,$to:expr,$end_y:expr) => {{
                view!(|_,w,cx|w.defer(cx,move |w,cx|{
                    let button=MouseButton::Left;
                    let position=point(px($from),px(104.));
                    w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position,pressed_button:None,modifiers:Default::default()}),cx);
                    w.dispatch_event(PlatformInput::MouseDown(MouseDownEvent{button,position,modifiers:Default::default(),click_count:1,first_mouse:false}),cx);
                    let position=point(px($to),px($end_y));
                    w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position,pressed_button:Some(button),modifiers:Default::default()}),cx);
                    w.dispatch_event(PlatformInput::MouseUp(MouseUpEvent{button,position,modifiers:Default::default(),click_count:1}),cx);
                }));
                pause!(250);
                view!(|_,w,cx|gpui_component::WindowExt::selected_text(w,cx).trim().to_owned())
            }};
        }
        let wrapped=format!("**DeepSeek** {}\n\n{}", "DeepSeek ".repeat(45), "Second paragraph for scrolling.\n\n".repeat(220));
        source!(&wrapped,0..0);
        view!(|d,w,cx|d.run(Op::Preview,w,cx));
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        pause!(300);
        // The text starts after the line numbers. Scale the selection span with the preview font.
        let start=f32::from(column::PREVIEW_SIDE+view!(|d,_,_|d.writing.panes.gutter))+1.;
        let word_end=start-1.+63.*f32::from(view!(|d,_,_|d.prefs.preview_font_size()))/14.;
        let forward=select_preview!(start,word_end);
        capture!("wrapped-selection.png");
        assert_eq!(forward,"DeepSeek");
        assert_eq!(select_preview!(word_end,start),"DeepSeek");
        macro_rules! selected_preview {
            () => {view!(|_,w,cx|gpui_component::WindowExt::selected_text(w,cx).trim().to_owned())};
        }

        macro_rules! preview_menu {
            ($x:expr,$y:expr)=>{{
                view!(|_,w,cx|w.defer(cx,move|w,cx|{
                    let button=MouseButton::Right;
                    let position=point(px($x),px($y));
                    w.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent{position,pressed_button:None,modifiers:Default::default()}),cx);
                    w.dispatch_event(PlatformInput::MouseDown(MouseDownEvent{button,position,modifiers:Default::default(),click_count:1,first_mouse:false}),cx);
                    w.dispatch_event(PlatformInput::MouseUp(MouseUpEvent{button,position,modifiers:Default::default(),click_count:1}),cx);
                }));
                pause!(250);
            }};
        }
        key!("cmd-a");
        let all=selected_preview!();
        assert!(all.starts_with("DeepSeek DeepSeek") && all.matches("Second paragraph for scrolling.").count()==220,"selected {} bytes, starts with {:?}",all.len(),all.chars().take(40).collect::<String>());
        capture!("select-all.png");
        wheel!(600.,400.,-2300.);
        assert_eq!(selected_preview!(),all);
        capture!("select-all-scrolled.png");
        key!("cmd-c");
        assert_eq!(view!(|_,_,cx|cx.try_global::<PreviewCopy>().map(|c|c.0.clone())).as_ref(),Some(&all));
        view!(|_,_,cx|cx.set_global(PreviewCopy(String::new())));
        key!("escape");
        assert!(selected_preview!().is_empty());
        wheel!(600.,400.,3000.);
        preview_menu!(56.,104.);
        click!(92.,214.);
        assert_eq!(selected_preview!(),all);
        preview_menu!(56.,104.);
        click!(92.,121.);
        assert_eq!(view!(|_,_,cx|cx.global::<PreviewCopy>().0.clone()),all);
        key!("cmd-f");
        view!(|d,w,cx|d.writing.search.as_ref().unwrap().input.update(cx,|s,cx|s.set_value("DeepSeek",w,cx)));
        key!("cmd-a");
        assert_eq!(view!(|d,_,cx|d.writing.search.as_ref().unwrap().input.read(cx).selected_range()),0..8);
        key!("escape");
        key!("cmd-a");
        assert_eq!(selected_preview!(),all);
        click!(55.,104.);
        assert!(selected_preview!().is_empty());
        assert_eq!(select_preview!(word_end,start),"DeepSeek");
        eprintln!("Select All / 221 preview blocks / scroll / menu copy / search focus / clear OK");
        preview_menu!(56.,104.);
        capture!("preview-menu.png");
        assert_eq!(selected_preview!(),"DeepSeek");
        key!("escape");
        assert_eq!(selected_preview!(),"DeepSeek");
        preview_menu!(56.,104.);
        click!(92.,121.);
        assert_eq!(view!(|_,_,cx|cx.try_global::<PreviewCopy>().map(|c|c.0.clone())).as_deref(),Some("DeepSeek"));
        preview_menu!(12.,180.);
        capture!("preview-menu-margin.png");
        click!(68.,226.);
        assert!(view!(|_,_,cx|cx.global::<PreviewCopy>().0.starts_with("DeepSeek DeepSeek") && cx.global::<PreviewCopy>().0.ends_with("Second paragraph for scrolling.")));
        preview_menu!(12.,180.);
        click!(68.,382.);
        until!(view!(|d,_,_|d.effective_layout()==Layout::Split));
        preview_menu!(780.,180.);
        click!(838.,254.);
        assert_eq!(view!(|_,_,cx|cx.global::<PreviewCopy>().0.clone()),wrapped);
        preview_menu!(780.,180.);
        click!(838.,354.);
        until!(view!(|d,_,_|d.effective_layout()==Layout::Preview));
        pause!(250);
        assert_eq!(select_preview!(word_end,start),"DeepSeek");
        eprintln!("Preview context menu / Escape / copy selection, text and Markdown / margin / split OK");
        wheel!(600.,400.,-45.);
        assert_eq!(selected_preview!(),"DeepSeek","partly clipped paragraph");
        // One event cannot pass blocks that have no height yet.
        for _ in 0..6 {wheel!(600.,400.,-300.);}
        assert!(view!(|d,_,_|d.tabs.current().view.scroll.logical_scroll_top().item_ix>6));
        let hidden=selected_preview!();
        wheel!(600.,400.,2400.);
        assert_eq!(view!(|d,_,_|d.tabs.current().view.scroll.logical_scroll_top().item_ix),0);
        capture!("selection-restored.png");
        assert_eq!(selected_preview!(),"DeepSeek","restored selection");
        assert_eq!(hidden,"DeepSeek","copy offscreen");
        assert_eq!(select_preview!(start,start+10.),"D");
        let multi=select_preview!(start,200.,195.);
        assert!(multi.starts_with("DeepSeek") && multi.contains("Second paragraph"),"{multi:?}");
        wheel!(600.,400.,-90.);
        assert_eq!(selected_preview!(),multi);
        wheel!(600.,400.,-1900.);
        assert_eq!(selected_preview!(),multi);
        wheel!(600.,400.,2500.);
        assert_eq!(selected_preview!(),multi);
        click!(300.,200.);
        assert!(selected_preview!().is_empty());
        wheel!(600.,400.,-1800.);
        wheel!(600.,400.,2400.);
        assert!(selected_preview!().is_empty());
        eprintln!("Selection survives clipping and virtualization / offscreen copy / click clears OK");
        view!(|d,w,cx|d.run(Op::Editor,w,cx));
        pause!(200);
        eprintln!("Soft-wrap selection / first letter / both drag directions OK");
        let heading="### 🔥 Снимать сейчас (score 8–10)\n\n**1. DeepSeek–V4.1–Flash–1214 — 9/10**\n\n- **Что случилось:** 14 декабря DeepSeek";
        source!(format!("\n{heading}"),0..0);
        key!("delete");
        assert_eq!(text!(),heading);
        key!("cmd-z");
        assert_eq!(text!(),format!("\n{heading}"));
        source!(format!("Ввод\n\n{heading}"),10..10);
        key!("backspace");
        assert_eq!(text!(),format!("Ввод\n{heading}"));
        let large_heading=format!("{heading}\n\n{}", "- **Пример:** 🔥 данные\n".repeat(1800));
        source!(format!("\n{large_heading}"),0..0);
        pause!(500);
        key!("delete");
        assert_eq!(text!(),large_heading);
        eprintln!("Delete / Undo / Backspace before Unicode heading OK");
        let unicode="Привет 👩🏽‍💻";
        source!(unicode,0..unicode.len());
        key!("cmd-u");
        assert_eq!(text!(),format!("<u>{unicode}</u>"));
        key!("cmd-z");assert_eq!(text!(),unicode);
        key!("cmd-shift-z");assert_eq!(text!(),format!("<u>{unicode}</u>"));
        key!("cmd-z");
        key!("cmd-alt-1");assert_eq!(text!(),format!("# {unicode}"));
        key!("cmd-z");assert_eq!(text!(),unicode);
        source!("- [x] готово","- [x] готово".len().."- [x] готово".len());
        key!("enter");assert_eq!(text!(),"- [x] готово\n- [ ] ");
        key!("enter");assert_eq!(text!(),"- [x] готово\n");
        key!("cmd-z");assert_eq!(text!(),"- [x] готово\n- [ ] ");
        key!("cmd-z");assert_eq!(text!(),"- [x] готово");
        source!("- item",6..6);
        key!("tab");assert_eq!(text!(),"  - item");
        key!("shift-tab");assert_eq!(text!(),"- item");
        source!("",0..0);
        view!(|d,w,cx|d.tabs.current().view.input.update(cx,|s,cx|s.replace_text_in_range(None,"(",w,cx)));
        pause!(160);assert_eq!(text!(),"()");
        assert_eq!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).selected_range()),1..1);
        key!("backspace");assert_eq!(text!(),"");
        key!("cmd-z");assert_eq!(text!(),"()");
        view!(|d,w,cx|d.tabs.current().view.input.update(cx,|s,cx|s.set_selection(1..1,w,cx)));
        view!(|d,w,cx|d.tabs.current().view.input.update(cx,|s,cx|s.replace_text_in_range(None,")",w,cx)));
        pause!(160);assert_eq!(text!(),"()");
        assert_eq!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).selected_range()),2..2);
        view!(|d,w,cx|{let old=d.prefs;d.prefs.smart_typing=false;d.changed(old,w,cx)});
        source!("",0..0);
        view!(|d,w,cx|d.tabs.current().view.input.update(cx,|s,cx|s.replace_text_in_range(None,"[",w,cx)));
        pause!(160);assert_eq!(text!(),"[");
        view!(|d,w,cx|{let old=d.prefs;d.prefs.smart_typing=true;d.changed(old,w,cx)});
        source!("",0..0);
        view!(|d,w,cx|d.tabs.current().view.input.update(cx,|s,cx|s.replace_text_in_range(None,"[]",w,cx)));
        pause!(160);assert_eq!(text!(),"[]");
        eprintln!("Formatting Unicode / native shortcuts / Undo and Redo / list continuation and exit / indent / pairs / pair deletion / skip closing / smart typing preference / paste OK");

        let original="Кот кот котик\ncat CAT cat42\n";
        source!(original,0..0);
        key!("cmd-alt-f");
        view!(|d,w,cx|{
            let s=d.writing.search.as_mut().unwrap();
            s.options=texodus_core::search::Options{regex:true,case_sensitive:false,whole_word:true};
            s.input.update(cx,|s,cx|s.set_value("(кот|cat)",w,cx));
            s.replacement.update(cx,|s,cx|s.set_value("$1!",w,cx));
            d.search_matches(w,cx);
        });
        until!(view!(|d,_,_|d.writing.search.as_ref().is_some_and(|s|s.matches.len()==4)));
        capture!("replace.png");
        click!(1145.,153.);
        until!(text!()=="Кот! кот! котик\ncat! CAT! cat42\n");
        key!("escape");key!("cmd-z");assert_eq!(text!(),original);
        key!("cmd-shift-z");assert_eq!(text!(),"Кот! кот! котик\ncat! CAT! cat42\n");
        key!("cmd-z");key!("cmd-alt-f");
        view!(|d,w,cx|{
            let s=d.writing.search.as_mut().unwrap();
            s.options.regex=true;
            s.input.update(cx,|s,cx|s.set_value("[",w,cx));
            d.search_matches(w,cx);
        });
        until!(view!(|d,_,_|d.writing.search.as_ref().unwrap().error.is_some()));
        capture!("search-error.png");
        assert_eq!(text!(),original);
        key!("escape");
        eprintln!("Regex / Unicode whole words / capture replacements / Replace All isolated Undo and Redo / invalid regex leaves document intact OK");

        source!("a a a",0..0);
        key!("cmd-alt-f");
        view!(|d,w,cx|{
            let s=d.writing.search.as_mut().unwrap();
            s.input.update(cx,|s,cx|s.set_value("a",w,cx));
            s.replacement.update(cx,|s,cx|s.set_value("bb",w,cx));
            d.search_matches(w,cx);
        });
        until!(view!(|d,_,_|d.writing.search.as_ref().is_some_and(|s|s.matches.len()==3)));
        key!("enter");key!("enter");
        view!(|d,w,cx|d.replace_current(w,cx));
        until!(text!()=="a bb a");
        until!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).selected_range()==(5..6)));
        view!(|d,w,cx|d.replace_current(w,cx));
        until!(text!()=="a bb bb");
        key!("escape");key!("cmd-z");assert_eq!(text!(),"a bb a");
        key!("cmd-z");assert_eq!(text!(),"a a a");
        source!("a a a",2..2);
        key!("cmd-f");
        view!(|d,w,cx|{
            d.writing.search.as_ref().unwrap().input.update(cx,|s,cx|s.set_value("a",w,cx));
            d.search_matches(w,cx);
        });
        until!(view!(|d,_,_|d.writing.search.as_ref().is_some_and(|s|s.matches.len()==3)));
        key!("enter");
        assert_eq!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).selected_range()),2..3);
        key!("escape");
        eprintln!("Search starts from the cursor OK");
        eprintln!("Replace One advances from a middle match / each replacement has separate Undo OK");
        let markdown="# Цвета\n\nСиний #38bdf8, акцент #ff8800, номер задачи #333.\n\n## Пример\n\n~~~python\ndef greet(name):\n    return f'Hello {name}'\n~~~\n\n## Цвета\n\nТекст внизу.\n";
        source!(markdown,0..0);
        view!(|d,w,cx|d.run(Op::Format(F::Toc),w,cx));
        let with_toc=text!();
        assert!(with_toc.contains("[Цвета](#цвета)")&&with_toc.contains("[Цвета](#цвета-1)"));
        key!("cmd-z");assert_eq!(text!(),markdown);
        view!(|d,w,cx|d.run(Op::Format(F::Toc),w,cx));
        view!(|d,w,cx|d.run(Op::Split,w,cx));
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        capture!("editor-050.png");
        let long=with_toc.replace("## Пример",&format!("{}## Пример","Supporting paragraph.\n\n".repeat(40)));
        source!(&long,0..0);
        view!(|d,w,cx|d.run(Op::Preview,w,cx));
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        pause!(300);
        let x=55.+f32::from(view!(|d,_,_|d.writing.panes.gutter));
        click!(x,127.);
        until!(view!(|d,_,_|d.tabs.current().view.scroll.logical_scroll_top().item_ix>0));
        view!(|d,_,cx|{
            d.tabs.current().view.scroll.scroll_to(ListOffset{item_ix:0,offset_in_item:px(0.)});
            cx.notify();
        });
        pause!(200);
        key!("cmd-f");
        view!(|d,w,cx|{
            let s=d.writing.search.as_ref().unwrap();
            s.input.update(cx,|s,cx|s.set_value("return",w,cx));
            d.search_matches(w,cx);
        });
        until!(view!(|d,_,_|d.writing.search.as_ref().is_some_and(|s|s.matches.len()==1)));
        key!("enter");
        let found=view!(|d,w,cx|{let s=d.writing.search.as_ref().unwrap();(d.effective_layout()==Layout::Preview,s.preview,s.selected,s.matches.len(),s.input.focus_handle(cx).is_focused(w),s.error.clone())});
        assert!(found.0&&found.2==Some(0),"{found:?}");
        assert!(view!(|d,_,_|d.tabs.current().view.scroll.logical_scroll_top().item_ix>0));
        capture!("preview-search.png");
        // A match deep inside one tall block and one in the last block become visible.
        let deep_text=format!("{}\n\n```\n{}needle one\n{}```\n\n{}\n\n> links in the **desc**needleiption\n","Intro.\n\n".repeat(30),"line\n".repeat(150),"line\n".repeat(80),"Outro.\n\n".repeat(3));
        source!(&deep_text,0..0);
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        // Replacing the text moved the focus to the hidden editor.
        view!(|d,w,cx|d.find(w,cx));
        view!(|d,w,cx|{
            d.writing.search.as_ref().unwrap().input.update(cx,|s,cx|s.set_value("needle",w,cx));
            d.search_matches(w,cx);
        });
        until!(view!(|d,_,_|d.writing.search.as_ref().is_some_and(|s|s.matches.len()==2)));
        key!("enter");
        until!(view!(|d,_,_|!d.writing.search.as_ref().unwrap().reveal.get()));
        pause!(200);
        let at=view!(|d,_,_|d.tabs.current().view.scroll.logical_scroll_top());
        assert!(at.item_ix==30&&at.offset_in_item>px(1000.),"{at:?}");
        capture!("preview-search-deep.png");
        key!("enter");
        until!(view!(|d,_,_|!d.writing.search.as_ref().unwrap().reveal.get()));
        capture!("preview-search-last.png");
        source!(&long,0..0);
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        key!("escape");
        view!(|d,w,cx|d.jump_slug("цвета-1",w,cx));
        assert!(view!(|d,_,_|d.tabs.current().view.scroll.logical_scroll_top().item_ix>0));
        eprintln!("Static TOC / Unicode unique anchors / HEX swatches / injected Python grammar / search in rendered text keeps Preview / heading navigation OK");
        // 0.6.0: render the shared GFM AST and edit a task through the real checkbox.
        fs::create_dir_all(root.join("media")).unwrap();
        fs::copy("fixtures/media/bands.png",root.join("media/bands.png")).unwrap();
        fs::copy("fixtures/gfm.md",root.join("gfm.md")).unwrap();
        view!(|d,w,cx| {
            d.run(Op::Split,w,cx);d.run(Op::Light,w,cx);
            let old=d.prefs;d.prefs.auto_save=false;d.prefs.sync=true;d.changed(old,w,cx);
            d.open(Some(root.join("gfm.md")),w,cx);
        });
        until!(view!(|d,_,_|!d.busy&&d.tabs.current().title()=="gfm.md"&&d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        let gfm_original=text!();
        let block_count=view!(|d,_,_|d.tabs.current().view.page.model.blocks.len());
        capture!("gfm-split.png");
        // A checkbox at the left edge of the preview text.
        macro_rules! task_x {() => {view!(|d,_,_|{
            let pane=d.tabs.current().view.scroll.viewport_bounds();
            let gutter=d.writing.panes.gutter;
            let column=d.column_width().map_or(pane.size.width,|width|(width+gutter).min(pane.size.width));
            f32::from(pane.left()+(pane.size.width-column)/2.+column::PREVIEW_SIDE+gutter)+7.
        })};}
        let task=view!(|d,_,_|f32::from(d.tabs.current().view.scroll.bounds_for_item(1).unwrap().top()+column::TOP))+13.;
        let x=task_x!();
        click!(x,task);
        until!(text!().starts_with("# GFM 0.6\n\n- [x]"));
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        assert!(view!(|d,_,_|d.tabs.current().view.page.reused>=block_count-1));
        assert_eq!(fs::read_to_string(root.join("gfm.md")).unwrap(),gfm_original);
        key!("cmd-z");
        until!(text!()==gfm_original);
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        assert!(!view!(|d,_,_|d.tabs.current().dirty()));
        eprintln!("Shared GFM / nested interactive tasks / click edits one byte / isolated Undo / unchanged blocks reuse prepared views OK");
        let image_key=view!(|d,_,_|d.tabs.current().view.page.image_key("media/bands.png").unwrap().to_string());
        let image_path=root.join("media/bands.png");
        let mut bytes=fs::read(&image_path).unwrap();bytes.push(0);fs::write(&image_path,bytes).unwrap();
        view!(|d,_,cx|d.refresh_resources(cx));
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        assert_ne!(view!(|d,_,_|d.tabs.current().view.page.image_key("media/bands.png").unwrap().to_string()),image_key);
        view!(|d,w,cx|d.run(Op::Preview,w,cx));
        capture!("gfm-preview.png");
        let task=view!(|d,_,_|f32::from(d.tabs.current().view.scroll.bounds_for_item(1).unwrap().top()+column::TOP))+13.;
        let x=task_x!();
        click!(x,task);
        until!(text!().starts_with("# GFM 0.6\n\n- [x]"));
        key!("cmd-z");
        until!(text!()==gfm_original);
        key!("cmd-shift-z");
        until!(text!().starts_with("# GFM 0.6\n\n- [x]"));
        key!("cmd-z");
        until!(text!()==gfm_original);
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        assert!(view!(|d,_,_|d.effective_layout()==Layout::Preview));
        eprintln!("Task toggle / keyboard Undo and Redo remain available in Preview Only OK");
        view!(|d,w,cx|d.jump_slug("texodus-fn-1",w,cx));
        assert!(view!(|d,_,_|d.tabs.current().view.scroll.logical_scroll_top().item_ix>0));
        view!(|d,w,cx|d.jump_slug("texodus-fnref-1-2",w,cx));
        eprintln!("Reference links / inline local images / image change invalidates cached resource / footnote anchors and backlinks OK");

        let long=format!("# First\n\nstart\n\n{}",(0..80).map(|i|format!("## Section {i}\n\nParagraph {i}, **bold text** and a second line.\nAnother source line.\n\n")).collect::<String>());
        view!(|d,w,cx|d.run(Op::Split,w,cx));
        source!(&long,2..2);
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        pause!(300);
        let selection=view!(|d,_,cx|d.tabs.current().view.input.read(cx).selected_range());
        let split_frame=view!(|d,_,_|d.writing.editor_bounds.unwrap());
        let split_left=f32::from(split_frame.left())+8.;
        edge_drag!(split_left,split_left+30.,1);
        release_edge!(split_left+30.);
        let narrower=view!(|d,_,_|d.writing.editor_bounds.unwrap());
        assert_eq!(narrower.size.width,split_frame.size.width-px(60.));
        assert_eq!(narrower.center().x,split_frame.center().x);
        let reset=f32::from(narrower.left())+1.;
        edge_drag!(reset,reset,2);
        release_edge!(reset);
        assert_eq!(view!(|d,_,_|d.prefs.document_width),0);
        eprintln!("Split column drag preserves pane center and resets OK");
        let original_width=view!(|d,w,cx|{
            let previous=d.prefs;
            d.prefs.document_width=360;
            d.prefs.sync=false;
            d.changed(previous,w,cx);
            previous.document_width
        });
        pause!(300);
        let start=view!(|d,_,cx|d.tabs.current().view.input.read(cx).scroll_offset().y);
        wheel!(25.,400.,-160.);
        assert_eq!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).scroll_offset().y),start-px(160.));
        wheel!(300.,400.,-160.);
        assert_eq!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).scroll_offset().y),start-px(320.));
        wheel!(540.,400.,320.);
        assert_eq!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).scroll_offset().y),start);
        // The previous document leaves its position. Blocks above it that were never shown have
        // no height yet, so one long wheel event would stop at the first measured one.
        view!(|d,_,cx|{d.tabs.current().view.scroll.scroll_to(ListOffset{item_ix:0,offset_in_item:px(0.)});cx.notify()});
        pause!(200);
        let initial_top=view!(|d,_,_|d.tabs.current().view.scroll.logical_scroll_top().item_ix);
        wheel!(1150.,400.,-400.);
        assert!(view!(|d,_,_|d.tabs.current().view.scroll.logical_scroll_top().item_ix)>initial_top);
        assert_eq!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).scroll_offset().y),start);
        wheel!(620.,400.,2000.);
        assert_eq!(view!(|d,_,_|d.tabs.current().view.scroll.logical_scroll_top().item_ix),0);
        view!(|d,w,cx|d.run(Op::Focus,w,cx));
        pause!(300);
        let focus_start=view!(|d,_,cx|d.tabs.current().view.input.read(cx).scroll_offset().y);
        wheel!(25.,400.,-160.);
        assert_eq!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).scroll_offset().y),focus_start-px(160.));
        view!(|d,w,cx|d.run(Op::Focus,w,cx));
        view!(|d,w,cx|{
            let previous=d.prefs;
            d.prefs.document_width=original_width;
            d.prefs.sync=true;
            d.changed(previous,w,cx);
        });
        pause!(300);
        eprintln!("Both margins scroll the hovered pane only / same delta as text OK");
        wheel!(1170.,400.,-1400.);
        until!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).scroll_offset().y<px(-100.)));
        until!(view!(|d,_,_|d.tabs.current().view.follow.is_none()));
        let reverse=view!(|d,_,cx|(d.tabs.current().view.input.read(cx).scroll_offset(),d.tabs.current().view.scroll.logical_scroll_top()));
        assert!(reverse.1.item_ix>0);
        assert!(view!(|d,_,_|d.tabs.current().view.preview_drives));
        pause!(600);
        assert_eq!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).scroll_offset()),reverse.0);
        assert_eq!(view!(|d,_,_|d.tabs.current().view.scroll.logical_scroll_top().item_ix),reverse.1.item_ix);
        assert_eq!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).selected_range()),selection);
        capture!("sync-from-preview.png");
        wheel!(300.,400.,-450.);
        assert!(!view!(|d,_,_|d.tabs.current().view.preview_drives));
        assert!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).scroll_offset().y<reverse.0.y));
        until!(view!(|d,_,_|d.tabs.current().view.scroll.logical_scroll_top().item_ix>reverse.1.item_ix));
        until!(view!(|d,_,_|d.tabs.current().view.follow.is_none()));
        let forward=view!(|d,_,cx|(d.tabs.current().view.input.read(cx).scroll_offset(),d.tabs.current().view.scroll.logical_scroll_top()));
        pause!(600);
        assert_eq!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).scroll_offset()),forward.0);
        assert_eq!(view!(|d,_,_|d.tabs.current().view.scroll.logical_scroll_top().item_ix),forward.1.item_ix);
        assert_eq!(text!(),long);
        assert_eq!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).selected_range()),selection);
        capture!("sync-from-editor.png");
        // One source line covers the screen in both panes: positions inside it correspond too.
        let tall=format!("# Tall\n\n{}\n\n{}\n\n{}",
            "A long paragraph is a single source line. ".repeat(40),
            "The second paragraph is just as long. ".repeat(160),
            "Tail.\n\n".repeat(60));
        let preview_font=view!(|d,w,cx|{
            let previous=d.prefs;d.prefs.preview_font=previous.editor_font;d.changed(previous,w,cx);previous.preview_font
        });
        source!(&tall,2..2);
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        wheel!(300.,400.,20000.);
        macro_rules! preview_top {() => {view!(|d,_,_|d.tabs.current().view.scroll.logical_scroll_top())};}
        assert_eq!(preview_top!().item_ix,0);
        let mut last=preview_top!();
        let mut inside=0;
        for _ in 0..12 {
            wheel!(300.,400.,-100.);
            let next=preview_top!();
            assert!((next.item_ix,next.offset_in_item)>(last.item_ix,last.offset_in_item),"{last:?} {next:?}");
            if next.item_ix==last.item_ix {
                let step=next.offset_in_item-last.offset_in_item;
                assert!(step>px(20.)&&step<px(300.),"{last:?} {next:?}");
                inside+=1;
            }
            last=next;
        }
        assert!(inside>8,"{inside}");
        // Upwards the block above the preview top has to open at its end, not at its start.
        let mut entered=false;
        for _ in 0..12 {
            wheel!(300.,400.,100.);
            let next=preview_top!();
            assert!((next.item_ix,next.offset_in_item)<(last.item_ix,last.offset_in_item),"{last:?} {next:?}");
            if next.item_ix+1==last.item_ix&&next.item_ix==1 {
                assert!(next.offset_in_item>px(300.),"{next:?}");
                entered=true;
            }
            last=next;
        }
        assert!(entered);
        // Equal font sizes: a paragraph with its blank line has the same height in both panes.
        view!(|d,_,cx|{
            use gpui_component::RopeExt as _;
            assert!(d.prefs.sync&&d.prefs.size==d.prefs.preview_font_size());
            let pane=&d.tabs.current().view;
            let state=pane.input.read(cx);
            let line=state.line_height().unwrap();
            let top=pane.scroll.logical_scroll_top().item_ix;
            for ix in top..3 {
                let row=|ix:usize|state.line_to_visual_row(state.text().offset_to_position(pane.page.model.blocks[ix].bytes.start).line as usize);
                let source=line*(row(ix+1)-row(ix)) as f32;
                let shown=pane.scroll.bounds_for_item(ix).unwrap().size.height;
                assert!((source-shown).abs()<=px(1.),"{ix}: {source:?} {shown:?}");
            }
        });
        view!(|d,_,cx|{
            // Whole pixels, so equal text also wraps equally.
            let panes=d.writing.panes;
            let input=d.tabs.current().view.input.read(cx);
            let column=d.column_width().unwrap();
            assert_eq!(d.writing.editor_bounds.unwrap().size.width,column+panes.editor_extra());
            let inset=f32::from(input.text_inset().unwrap());
            assert_eq!(inset,inset.round());
        });
        capture!("split-aligned.png");
        // One gesture moves both panes by the same distance.
        let (before_y,before)=(view!(|d,_,cx|d.tabs.current().view.input.read(cx).scroll_offset().y),preview_top!());
        wheel!(300.,400.,-40.);
        let (after_y,after)=(view!(|d,_,cx|d.tabs.current().view.input.read(cx).scroll_offset().y),preview_top!());
        assert_eq!(before.item_ix,after.item_ix);
        assert_eq!(before_y-after_y,px(40.));
        assert!((after.offset_in_item-before.offset_in_item-px(40.)).abs()<=px(1.),"{before:?} {after:?}");
        // The other direction, with a small step inside the paragraph.
        wheel!(900.,400.,-300.);
        macro_rules! editor_y {() => {view!(|d,_,cx|d.tabs.current().view.input.read(cx).scroll_offset().y)};}
        let y=editor_y!();
        wheel!(900.,400.,-60.);
        let step=y-editor_y!();
        assert!(step>px(10.)&&step<px(180.),"{step:?}");
        // A distant jump arrives in several frames and only moves forward.
        wheel!(300.,400.,20000.);
        view!(|_,w,cx|w.defer(cx,|w,cx|{
            w.dispatch_event(PlatformInput::ScrollWheel(ScrollWheelEvent{position:point(px(300.),px(400.)),delta:ScrollDelta::Pixels(point(px(0.),px(-600.))),touch_phase:TouchPhase::Moved,..Default::default()}),cx);
        }));
        let mut seen=vec![preview_top!()];
        for _ in 0..90 {
            cx.background_executor().timer(Duration::from_millis(8)).await;
            let next=preview_top!();
            let previous=seen.last().unwrap();
            assert!((next.item_ix,next.offset_in_item)>=(previous.item_ix,previous.offset_in_item),"{seen:?} {next:?}");
            if (next.item_ix,next.offset_in_item)!=(previous.item_ix,previous.offset_in_item) {seen.push(next);}
        }
        // A covered window gets no animation frames, only the first and the last step.
        assert!(seen.len()>1,"{seen:?}");
        assert!(view!(|d,_,_|d.tabs.current().view.follow.is_none()));
        eprintln!("Synchronized scrolling is continuous inside long paragraphs, in both directions and between frames OK ({} positions of one jump)",seen.len());
        let numbered="# Title\n\nFirst line\nsecond **bold\nthird** line\n\n- one\n- two\n  - nested\n- three\n\n```rust\nlet a = 1;\n\nlet b = 2;\n```\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\n---\n\n> quote\n> again\n\n- item\n\nFormula $x^2$ here\nand after it\n";
        view!(|d,w,cx|{let previous=d.prefs;assert!(!previous.preview_lines);d.prefs.preview_lines=true;d.changed(previous,w,cx)});
        source!(numbered,0..0);
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        wheel!(300.,400.,20000.);
        until!(view!(|d,_,_|d.tabs.current().view.follow.is_none()));
        macro_rules! numbers {() => {{
            view!(|_,_,cx|{cx.set_global(PreviewLines::default());cx.notify()});
            pause!(200);
            view!(|_,_,cx|cx.global::<PreviewLines>().0.clone())
        }};}
        let numbers=numbers!();
        capture!("preview-lines.png");
        // Every line has a number, also blank ones and hidden markup.
        macro_rules! all_lines {($numbers:expr,$least:expr) => {
            let last=*$numbers.keys().last().unwrap();
            assert!(last>=$least,"{:?}",$numbers);
            assert!($numbers.keys().copied().eq(1..=last),"{:?}",$numbers);
            assert!($numbers.values().is_sorted_by(|a,b|a<b),"{:?}",$numbers);
        };}
        all_lines!(numbers,27);
        view!(|d,_,cx|{
            use gpui_component::RopeExt as _;
            let state=d.tabs.current().view.input.read(cx);
            // The heading takes some room from the blank line under it.
            for line in 3..=17 {
                let at=state.text().line_start_offset(line-1);
                let source=state.range_to_bounds(&(at..at)).unwrap().top();
                assert!((source-numbers[&line]).abs()<=px(1.),"{line}: {source:?} {numbers:?}");
            }
        });
        let numbered_width=view!(|d,_,_|{assert!(d.writing.panes.gutter>px(0.));d.column_width().unwrap()});
        view!(|d,w,cx|{let previous=d.prefs;d.prefs.preview_lines=false;d.changed(previous,w,cx)});
        assert!(numbers!().is_empty());
        assert!(view!(|d,_,_|d.writing.panes.gutter==px(0.)&&d.column_width().unwrap()>=numbered_width));
        capture!("preview-lines-off.png");
        view!(|d,w,cx|{let previous=d.prefs;d.prefs.preview_lines=true;d.changed(previous,w,cx)});
        assert_eq!(numbers!(),numbers);
        // Every kind of block inside a list item, and one bullet per item.
        let nested="- item\n\n  ```\n  inside\n  ```\n\n  | A |\n  | --- |\n  | 1 |\n\n  > quote\n\n  after\n\n  - nested\n\n  tail\n\n1. ```\n   first\n   ```\n\n- [ ] task\n\n  ```\n  code\n  ```\n";
        source!(nested,0..0);
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        let rows=numbers!();
        capture!("list-blocks.png");
        all_lines!(rows,26);
        eprintln!("Code, tables and quotes inside list items OK");
        eprintln!("Preview line numbers / same rows as the editor / setting off and on OK");
        view!(|d,w,cx|{let previous=d.prefs;d.prefs.preview_font=preview_font;d.prefs.preview_lines=false;d.changed(previous,w,cx)});
        source!(&long,selection.clone());
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        pause!(450);
        let forward=view!(|d,_,cx|(d.tabs.current().view.input.read(cx).scroll_offset(),d.tabs.current().view.scroll.logical_scroll_top()));
        view!(|d,w,cx|d.run(Op::Sync,w,cx));
        wheel!(900.,400.,-500.);
        assert_eq!(view!(|d,_,cx|d.tabs.current().view.input.read(cx).scroll_offset()),forward.0);
        view!(|d,w,cx|d.run(Op::Sync,w,cx));
        eprintln!("Real wheel events / preview-to-source and source-to-preview / no feedback loop / caret and text unchanged / sync opt-out OK");
        let checklist=format!("# Checklist\n\n{}",(0..100).map(|i|format!("- [ ] Task {i}\n")).collect::<String>());
        source!(&checklist,2..2);
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        pause!(250);
        wheel!(900.,400.,-1100.);
        let top=view!(|d,_,_|d.tabs.current().view.scroll.logical_scroll_top());
        assert_eq!(top.item_ix,1);assert!(top.offset_in_item>px(500.));
        view!(|d,w,cx|{
            let task=d.tabs.current().view.page.model.blocks[1].tasks[60].clone();
            d.toggle_task(d.tabs.current().stamp,task.item,task.checked,w,cx);
        });
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        pause!(350);
        let after=view!(|d,_,_|d.tabs.current().view.scroll.logical_scroll_top());
        assert_eq!(after.item_ix,top.item_ix);
        assert!((f32::from(after.offset_in_item-top.offset_in_item)).abs()<1.);
        assert!(text!().contains("- [x] Task 60"));
        eprintln!("Task change inside a long list preserves its nonzero in-block scroll offset OK");
        fs::copy("fixtures/media/example.svg",root.join("media/example.svg")).unwrap();
        let diagrams=include_str!("../../../fixtures/mermaid.md");
        view!(|d,w,cx|d.run(Op::Light,w,cx));
        source!(diagrams,0..0);
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)&&d.tabs.current().view.page.diagram(1).is_some()));
        let light=view!(|d,_,cx|{
            let pane=&d.tabs.current().view;
            pane.scroll.scroll_to(ListOffset{item_ix:0,offset_in_item:px(0.)});
            assert!(pane.page.diagram(2).unwrap().is_ok());
            assert!(pane.page.diagram(3).unwrap().is_err());
            assert!(pane.page.image_loaded("media/example.svg"));
            cx.notify();
            pane.page.diagram(1).unwrap().as_ref().unwrap().clone()
        });
        capture!("mermaid-light.png");
        source!(format!("{diagrams}\nExtra paragraph\n"),0..0);
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        assert!(view!(|d,_,_|std::sync::Arc::ptr_eq(&light,d.tabs.current().view.page.diagram(1).unwrap().as_ref().unwrap())));
        view!(|d,w,cx|d.run(Op::Dark,w,cx));
        until!(view!(|d,_,cx|cx.theme().is_dark()&&d.tabs.current().view.page.diagram(1).is_some_and(|v|v.as_ref().is_ok_and(|v|!std::sync::Arc::ptr_eq(&light,v)))));
        capture!("mermaid-dark.png");
        assert_eq!(text!(),format!("{diagrams}\nExtra paragraph\n"));
        eprintln!("Mermaid flowchart / sequence / invalid source / cache reuse / dark theme OK");
        let formulas=include_str!("../../../fixtures/formulas.md");
        source!(formulas,0..0);
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        let dark_formula=view!(|d,_,cx|{
            let pane=&d.tabs.current().view;
            pane.scroll.scroll_to(ListOffset{item_ix:0,offset_in_item:px(0.)});
            assert!(pane.page.diagram(4).unwrap().is_ok());
            assert!(pane.page.diagram(6).unwrap().is_ok());
            assert!(pane.page.diagram(8).unwrap().is_err());
            cx.notify();
            pane.page.diagram(2).unwrap().as_ref().unwrap().clone()
        });
        capture!("formula-dark.png");
        source!(format!("{formulas}\nExtra\n"),0..0);
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        assert!(view!(|d,_,_|std::sync::Arc::ptr_eq(&dark_formula,d.tabs.current().view.page.diagram(2).unwrap().as_ref().unwrap())));
        view!(|d,w,cx|d.run(Op::Light,w,cx));
        until!(view!(|d,_,cx|!cx.theme().is_dark()&&d.tabs.current().view.page.diagram(2).is_some_and(|v|v.as_ref().is_ok_and(|v|!std::sync::Arc::ptr_eq(&dark_formula,v)))));
        capture!("formula-light.png");
        assert_eq!(text!(),format!("{formulas}\nExtra\n"));
        source!(formulas.replace("\\frac{\n", "\\frac{1}{2}\n"),0..0);
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)&&d.tabs.current().view.page.diagram(8).is_some_and(Result::is_ok)));
        eprintln!("Display math / single line / sum and integral / matrix / invalid input / cache / theme OK");
        let inline=include_str!("../../../fixtures/inline-math.md");
        source!(inline,0..0);
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        let light_key=view!(|d,_,cx|{
            let pane=&d.tabs.current().view;
            pane.scroll.scroll_to(ListOffset{item_ix:0,offset_in_item:px(0.)});
            assert!(pane.page.inline_key(r"\frac{5}{2}").is_some());
            assert!(pane.page.inline_key(r"\frac{").is_none());
            assert!(pane.page.inline_key("x^2").is_none());
            cx.notify();
            pane.page.inline_key("E=mc^2").unwrap().to_string()
        });
        capture!("inline-light.png");
        source!(inline.replace("Энергия","Полная энергия"),0..0);
        until!(view!(|d,_,_|d.tabs.current().view.rendered==Some(d.tabs.current().stamp)));
        assert!(view!(|d,_,_|d.tabs.current().view.page.inline_key("E=mc^2")==Some(light_key.as_str())));
        view!(|d,w,cx|d.run(Op::Dark,w,cx));
        until!(view!(|d,_,cx|cx.theme().is_dark()&&d.tabs.current().view.page.inline_key("E=mc^2").is_some_and(|k|k!=light_key)));
        capture!("inline-dark.png");
        assert_eq!(text!(),inline.replace("Энергия","Полная энергия"));
        eprintln!("Inline math / fraction / code and malformed fallback / cache / theme OK");
        let export_doc=include_str!("../../../fixtures/export.md");
        let before=fs::read(root.join("gfm.md")).unwrap();
        source!(export_doc,0..0);
        until!(view!(|d,_,_|d.tabs.current().dirty()));
        use exporting::Format::*;
        for (format,name) in [(Html,"example.html"),(Pdf,"example.pdf"),(Txt,"example.txt")]{
            view!(|d,w,cx|d.export_to(format,Some(root.join(name)),w,cx));
            until!(view!(|d,_,_|!d.busy));
            let message=view!(|d,_,_|d.message.clone());
            assert!(message.is_none(),"{message:?}");
            assert!(fs::metadata(root.join(name)).unwrap().len()>100);
            assert!(view!(|d,_,_|d.tabs.current().dirty()));
            assert_eq!(text!(),export_doc);
            assert_eq!(before,fs::read(root.join("gfm.md")).unwrap());
        }
        let html=fs::read_to_string(root.join("example.html")).unwrap();
        assert_eq!(html.matches("src=\"data:image/").count(),5);
        assert!(fs::read(root.join("example.pdf")).unwrap().starts_with(b"%PDF-"));
        assert!(fs::read_to_string(root.join("example.txt")).unwrap().contains("[x] Сверить"));
        eprintln!("HTML / PDF / TXT from unsaved edits / embedded assets / unchanged source OK");
        eprintln!("SMOKE PASS");
        view!(|_, w, _| w.remove_window());
    })
    .detach();
}
