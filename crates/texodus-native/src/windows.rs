use super::*;
use texodus_core::{session::Session, workspace::WindowList};

struct Record {
    view: WeakEntity<Desk>,
    window: AnyWindowHandle,
    slot: u64,
    directory: PathBuf,
    paths: Vec<(Id, PathBuf)>,
    busy: bool,
}
pub(super) struct Windows {
    root: PathBuf,
    active: Option<AnyWindowHandle>,
    list: WindowList,
    records: Vec<Record>,
    quit: quit::Queue<AnyWindowHandle>,
    retry: Option<Task<()>>,
    #[cfg(target_os = "macos")]
    installing: bool,
    mutating: bool,
    pub smoke: bool,
}
impl Global for Windows {}
pub(super) fn open_paths(cx: &App) -> Vec<PathBuf> {
    cx.global::<Windows>()
        .records
        .iter()
        .flat_map(|r| r.paths.iter().map(|(_, p)| p.clone()))
        .collect()
}
pub(super) fn other_paths(directory: &std::path::Path, cx: &App) -> Vec<PathBuf> {
    cx.global::<Windows>()
        .records
        .iter()
        .filter(|r| r.directory != directory)
        .flat_map(|r| r.paths.iter().map(|(_, p)| p.clone()))
        .collect()
}
/// Current text of the documents in other windows.
pub(super) fn open_texts(
    except: EntityId,
    cx: &App,
) -> Vec<(PathBuf, gpui_component::input::Rope)> {
    cx.global::<Windows>()
        .records
        .iter()
        .filter(|r| r.view.entity_id() != except)
        .filter_map(|r| r.view.upgrade())
        .flat_map(|view| {
            view.read(cx)
                .tabs
                .docs
                .iter()
                .filter_map(|d| {
                    let path = d.disk.as_ref()?.path.clone();
                    Some((path, d.view.input.read(cx).text().clone()))
                })
                .collect::<Vec<_>>()
        })
        .collect()
}
pub(super) fn init(root: PathBuf, smoke: bool, cx: &mut App) {
    let list = WindowList::load(&root.join("windows.json")).unwrap_or_default();
    cx.set_global(Windows {
        root,
        active: None,
        list,
        records: vec![],
        quit: Default::default(),
        retry: None,
        #[cfg(target_os = "macos")]
        installing: false,
        mutating: false,
        smoke,
    });
}
pub(super) fn launch(
    prefs: Settings,
    warning: Option<String>,
    initial: Option<PathBuf>,
    cx: &mut App,
) {
    let slots = {
        let state = cx.global::<Windows>();
        if prefs.restore_session && !state.list.slots.is_empty() {
            state.list.slots.clone()
        } else {
            let mut slots = vec![0];
            slots.extend(state.list.slots.iter().copied().filter(|slot| {
                *slot != 0
                    && Session::load(
                        &state
                            .root
                            .join("windows")
                            .join(slot.to_string())
                            .join("session.json"),
                    )
                    .is_ok_and(|s| s.drafts().next().is_some())
            }));
            slots
        }
    };
    cx.global_mut::<Windows>().list.slots = slots.clone();
    for (i, slot) in slots.into_iter().enumerate() {
        open(
            slot,
            prefs,
            if i == 0 { warning.clone() } else { None },
            if i == 0 { initial.clone() } else { None },
            cx,
        );
    }
}
fn save_list(cx: &mut App) {
    let state = cx.global::<Windows>();
    if !state.smoke
        && let Err(e) = state.list.store(&state.root.join("windows.json"))
    {
        eprintln!("Cannot store window list · {e}");
    }
}
pub(super) fn new(prefs: Settings, cx: &mut App) {
    let state = cx.global_mut::<Windows>();
    state.list.next = state
        .list
        .next
        .max(state.list.slots.iter().copied().max().unwrap_or(0))
        + 1;
    let slot = state.list.next;
    open(slot, prefs, None, None, cx);
}
fn open(
    slot: u64,
    prefs: Settings,
    warning: Option<String>,
    initial: Option<PathBuf>,
    cx: &mut App,
) {
    let state = cx.global::<Windows>();
    let smoke = state.smoke;
    let directory = if slot == 0 {
        state.root.clone()
    } else {
        state.root.join("windows").join(slot.to_string())
    };
    let appearance = (prefs.theme, prefs.scheme);
    let (mut prefs, warning) = if directory.join("settings.json").exists() {
        let (prefs, problem) = Settings::load(&directory.join("settings.json"));
        (prefs, warning.or(problem))
    } else {
        (prefs, warning)
    };
    (prefs.theme, prefs.scheme) = appearance;
    let mut restore = Session::load(&directory.join("session.json")).unwrap_or_default();
    if let Some(path) = &initial
        && path.is_file()
    {
        restore
            .paths
            .push(path.canonicalize().unwrap_or(path.clone()));
    }
    let saved =
        restore
            .window
            .filter(|_| prefs.restore_session)
            .and_then(|[x, y, width, height]| {
                let origin = point(px(x as f32), px(y as f32));
                let screen = cx
                    .displays()
                    .into_iter()
                    .map(|d| d.visible_bounds())
                    .find(|b| b.contains(&origin))?;
                let size = size(
                    px(width.max(760) as f32).min(screen.size.width),
                    px(height.max(460) as f32).min(screen.size.height),
                );
                let origin = point(
                    origin.x.min(screen.right() - size.width),
                    origin.y.min(screen.bottom() - size.height),
                );
                Some(WindowBounds::Windowed(Bounds::new(origin, size)))
            });
    let options = WindowOptions {
        focus: !smoke,
        #[cfg(target_os = "macos")]
        titlebar: Some(TitlebarOptions {
            traffic_light_position: Some(point(px(18.), px(19.))),
            ..gpui_component::TitleBar::title_bar_options()
        }),
        app_id: Some(APP_ID.into()),
        window_bounds: Some(
            saved.unwrap_or_else(|| WindowBounds::centered(size(px(1180.), px(780.)), cx)),
        ),
        window_min_size: Some(size(px(760.), px(460.))),
        ..Default::default()
    };
    let register = directory.clone();
    match cx.open_window(options, |w, cx| {
        let view = cx.new(|cx| {
            let (mut profile, events) = profile::Profile::new(directory, cx);
            profile.split = restore.split.filter(|_| prefs.restore_session);
            let mut desk = Desk::new(prefs, warning, profile, w, cx);
            Desk::listen(events, w, cx);
            if smoke && slot == 0 {
                desk.restoring = false;
                #[cfg(feature = "smoke")]
                smoke::start(w, cx);
            } else {
                desk.restore(initial, w, cx);
            }
            desk
        });
        let state = cx.global_mut::<Windows>();
        if !state.list.slots.contains(&slot) {
            state.list.slots.push(slot);
        }
        state.records.push(Record {
            view: view.downgrade(),
            window: w.window_handle(),
            slot,
            directory: register,
            paths: restore.paths.into_iter().map(|p| (0, p)).collect(),
            busy: !(smoke && slot == 0),
        });
        cx.new(|cx| Root::new(view, w, cx))
    }) {
        Ok(_) => save_list(cx),
        Err(e) => eprintln!("Unable to create window · {e}"),
    }
}
pub(super) fn paths(d: &Desk, cx: &mut App) {
    if !cx.has_global::<Windows>() {
        return;
    }
    if let Some(record) = cx
        .global_mut::<Windows>()
        .records
        .iter_mut()
        .find(|r| r.directory == d.profile.directory)
    {
        record.paths = d.tabs.paths();
        record.busy = d.busy;
    }
}
pub(super) fn busy(d: &Desk, cx: &mut App) {
    if !cx.has_global::<Windows>() {
        return;
    }
    if let Some(r) = cx
        .global_mut::<Windows>()
        .records
        .iter_mut()
        .find(|r| r.directory == d.profile.directory)
    {
        r.busy = d.busy;
    }
}
pub(super) fn any_busy(cx: &App) -> bool {
    cx.global::<Windows>().mutating || cx.global::<Windows>().records.iter().any(|r| r.busy)
}
pub(super) fn route(
    path: &std::path::Path,
    except: Option<EntityId>,
    hit: Option<texodus_core::project_search::Hit>,
    cx: &mut App,
) -> bool {
    let Some((view, window, id)) = cx
        .global::<Windows>()
        .records
        .iter()
        .filter(|r| Some(r.view.entity_id()) != except)
        .find_map(|r| {
            r.paths
                .iter()
                .find(|(_, p)| p == path || texodus_core::files::same(p, path))
                .map(|(id, _)| (r.view.clone(), r.window, *id))
        })
    else {
        return false;
    };
    let path = path.to_owned();
    if id == 0 {
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(100))
                .await;
            cx.update(|cx| external(vec![path], cx));
        })
        .detach();
        return true;
    }
    cx.defer(move |cx| {
        _ = window.update(cx, |_, w, cx| {
            if !cx.global::<Windows>().smoke {
                w.activate_window();
            }
            _ = view.update(cx, |d, cx| {
                if id == 0 {
                    d.open(Some(path), w, cx)
                } else {
                    d.activate(id, w, cx);
                    if let Some(hit) = hit {
                        d.show_match(hit, w, cx);
                    }
                }
            });
        });
    });
    true
}

#[cfg(target_os = "macos")]
pub(super) fn quit_for_update(cx: &mut App) {
    if any_busy(cx) || cx.global::<Windows>().quit.active() {
        updater::finish(false);
        return;
    }
    cx.global_mut::<Windows>().installing = true;
    quit(cx);
}

fn cancel_quit(cx: &mut App) {
    let state = cx.global_mut::<Windows>();
    state.quit.cancel();
    state.retry = None;
    #[cfg(target_os = "macos")]
    if std::mem::take(&mut state.installing) {
        updater::finish(false);
    }
    #[cfg(target_os = "macos")]
    termination::reply(false);
}
/// Cancel the quit if this window was closing and stays open.
pub(super) fn operation_ended(directory: &std::path::Path, cx: &mut App) {
    let state = cx.global_mut::<Windows>();
    if let Some(window) = state
        .records
        .iter()
        .find(|r| r.directory == directory)
        .map(|r| r.window)
        && state.quit.ended(window)
    {
        cancel_quit(cx);
    }
}
pub(super) fn quit(cx: &mut App) {
    let state = cx.global_mut::<Windows>();
    if state.quit.active() {
        return;
    }
    state.quit.start(state.records.iter().map(|r| r.window));
    next_quit(cx);
}
fn next_quit(cx: &mut App) {
    let state = cx.global_mut::<Windows>();
    state.retry = None;
    let open: Vec<_> = state
        .records
        .iter()
        .map(|r| (r.window, r.busy || state.mutating))
        .collect();
    match state.quit.next(&open) {
        quit::Step::Idle => {}
        quit::Step::Wait => {
            let task = cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(100))
                    .await;
                cx.update(next_quit);
            });
            cx.global_mut::<Windows>().retry = Some(task);
        }
        quit::Step::Close(window) => {
            let view = state
                .records
                .iter()
                .find(|r| r.window == window)
                .map(|r| r.view.clone());
            cx.defer(move |cx| {
                let started = window.update(cx, |_, w, cx| {
                    view.is_some_and(|view| {
                        view.update(cx, |d, cx| {
                            let ready = !d.busy && !mutating(cx);
                            d.close(true, w, cx);
                            ready
                        })
                        .unwrap_or(false)
                    })
                });
                // Never leave a quit waiting for a window that did not start closing.
                if !started.unwrap_or(false) {
                    cancel_quit(cx);
                }
            });
        }
        quit::Step::Stopped => cancel_quit(cx),
        quit::Step::Finish => {
            #[cfg(target_os = "macos")]
            if std::mem::take(&mut state.installing) {
                updater::finish(true);
            }
            #[cfg(target_os = "macos")]
            if termination::reply(true) {
                return;
            }
            cx.quit();
        }
    }
}
pub(super) fn closed(directory: &std::path::Path, cx: &mut App) {
    let state = cx.global_mut::<Windows>();
    let (slot, window) = state
        .records
        .iter()
        .find(|r| r.directory == directory)
        .map(|r| (r.slot, r.window))
        .unzip();
    state.records.retain(|r| r.directory != directory);
    if let Some(window) = window {
        state.quit.closed(window);
    }
    if !state.quit.active() && !state.records.is_empty() {
        state.list.slots.retain(|s| Some(*s) != slot);
    }
    save_list(cx);
    next_quit(cx);
}
pub(super) fn broadcast_paths(from: PathBuf, to: Option<PathBuf>, except: EntityId, cx: &mut App) {
    let records: Vec<_> = cx
        .global::<Windows>()
        .records
        .iter()
        .filter(|r| r.view.entity_id() != except)
        .map(|r| (r.view.clone(), r.window))
        .collect();
    cx.defer(move |cx| {
        for (view, handle) in records {
            _ = handle.update(cx, |_, w, cx| {
                _ = view.update(cx, |d, cx| d.retarget(&from, to.as_deref(), w, cx));
            });
        }
    });
}
pub(super) fn external(paths: Vec<PathBuf>, cx: &mut App) {
    if cx.global::<Windows>().records.is_empty() {
        let prefs = Settings::load(&cx.global::<Windows>().root.join("settings.json")).0;
        new(prefs, cx);
    }
    let pending = paths
        .into_iter()
        .map(|p| p.canonicalize().unwrap_or(p))
        .filter(|p| !route(p, None, None, cx))
        .collect::<Vec<_>>();
    let state = cx.global::<Windows>();
    let record = state
        .records
        .iter()
        .find(|r| Some(r.window) == state.active)
        .or_else(|| state.records.last())
        .map(|r| (r.view.clone(), r.window));
    if let Some((view, window)) = record {
        cx.defer(move |cx| {
            _ = window.update(cx, |_, w, cx| {
                if !cx.global::<Windows>().smoke {
                    w.activate_window();
                }
                if !pending.is_empty() {
                    _ = view.update(cx, |d, cx| d.open_many(pending, w, cx));
                }
            });
        });
    }
}
pub(super) fn mutating(cx: &App) -> bool {
    cx.global::<Windows>().mutating
}
pub(super) fn mutation(value: bool, cx: &mut App) {
    cx.global_mut::<Windows>().mutating = value;
}

pub(super) fn appearance(prefs: Settings, except: EntityId, cx: &mut App) {
    let records = cx
        .global::<Windows>()
        .records
        .iter()
        .filter(|r| r.view.entity_id() != except)
        .map(|r| (r.view.clone(), r.window))
        .collect::<Vec<_>>();
    cx.defer(move |cx| {
        for (view, w) in records {
            _ = w.update(cx, |_, _, cx| {
                _ = view.update(cx, |d, cx| {
                    if d.prefs.theme != prefs.theme || d.prefs.scheme != prefs.scheme {
                        d.prefs.theme = prefs.theme;
                        d.prefs.scheme = prefs.scheme;
                        d.refresh(cx);
                        d.persist(cx);
                        cx.notify();
                    }
                });
            });
        }
    });
}
#[cfg(feature = "smoke")]
pub(super) fn handles(cx: &App) -> Vec<(WeakEntity<Desk>, AnyWindowHandle)> {
    cx.global::<Windows>()
        .records
        .iter()
        .map(|r| (r.view.clone(), r.window))
        .collect()
}

pub(super) fn duplicates(d: &Desk, cx: &App) -> Vec<Id> {
    let records = &cx.global::<Windows>().records;
    let before = records
        .iter()
        .position(|r| r.directory == d.profile.directory)
        .unwrap_or(0);
    d.tabs
        .paths()
        .into_iter()
        .filter(|(_, path)| {
            records[..before].iter().any(|r| {
                r.paths
                    .iter()
                    .any(|(_, p)| p == path || texodus_core::files::same(p, path))
            })
        })
        .map(|(id, _)| id)
        .collect()
}

pub(super) fn active(window: AnyWindowHandle, cx: &mut App) {
    cx.global_mut::<Windows>().active = Some(window);
}
pub(super) fn anchor(slug: &str, w: &mut Window, cx: &mut App) {
    if let Some(view) = cx
        .global::<Windows>()
        .records
        .iter()
        .find(|r| r.window == w.window_handle())
        .map(|r| r.view.clone())
    {
        _ = view.update(cx, |d, cx| d.jump_slug(slug, w, cx));
    }
}

pub(super) fn task(stamp: Stamp, item: usize, checked: bool, w: &mut Window, cx: &mut App) {
    if let Some(view) = cx
        .global::<Windows>()
        .records
        .iter()
        .find(|r| r.window == w.window_handle())
        .map(|r| r.view.clone())
    {
        _ = view.update(cx, |d, cx| d.toggle_task(stamp, item, checked, w, cx));
    }
}
