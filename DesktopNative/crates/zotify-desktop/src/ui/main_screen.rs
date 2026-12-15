//! The signed-in app, laid out for a desktop window (MainScreen.kt): the sidebar on the left,
//! the page in the middle, Now playing + Up next on the right, and the player along the bottom.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use zotify_core::data::credentials::Credentials;
use zotify_core::data::error::AppError;
use zotify_core::data::models::Playlist;
use zotify_core::playback::source::QueueSource;
use zotify_core::playback::state::PlayerState;
use zrt::flow::{StateFlow, Subscription};
use zrt::rt;
use zui::anim::Spec;
use zui::input::{Key, KeyEvent};
use zui::lazy::LazyState;
use zui::modifier::{Align, Arrangement, Modifier};
use zui::paint::Shape;
use zui::transition::{Change, ContentTransform};
use zui::ui::Ui;

use crate::app::App;
use crate::ui::back::{BackDispatcher, back_handler};
use crate::ui::collection::screen::{CollectionProps, collection_screen};
use crate::ui::collection::view_model::CollectionViewModel;
use crate::ui::components::page_light;
use crate::ui::components::rows::WideLists;
use crate::ui::components::toast::{ToastMessage, toast};
use crate::ui::home::screen::{HomeProps, home_screen};
use crate::ui::home::snapshot;
use crate::ui::home::view_model::HomeViewModel;
use crate::ui::library::screen::{LibraryProps, library_screen};
use crate::ui::library::view_model::LibraryViewModel;
use crate::ui::navigation::{Entry, Move, Navigator, Route, Tab, kept};
use crate::ui::player::bar::{BAR_HEIGHT, BarActions, player_bar};
use crate::ui::player::panel::{PANEL_WIDTH, now_playing_panel};
use crate::ui::player::up_next::UpNextActions;
use crate::ui::playlists::actions::PlaylistActions;
use crate::ui::playlists::overlays::playlist_overlays;
use crate::ui::sidebar::{RAIL_WIDTH, SIDEBAR_WIDTH, SidebarActions, SidebarPlace, sidebar};
use crate::ui::theme::{colors, motion};

/// Room under the last row of every page.
const PAGE_BOTTOM: f32 = 32.0;
/// Under this window width the sidebar becomes a rail of icons.
const COMPACT_BELOW: f32 = 1000.0;
/// From this window width, Now playing sits beside the page instead of over it.
const DOCK_PANEL_FROM: f32 = 1180.0;
/// From this page width, song lists show the album too.
const WIDE_LISTS_FROM: f32 = 720.0;

/// Navigation, the sidebar's playlists and the one message slot shared by every page.
pub struct MainViewModel {
    app: Rc<App>,
    pub navigator: Navigator,
    pub toast: StateFlow<Option<ToastMessage>>,
    /// Your playlists, for the sidebar. Kept as they were if a reload fails.
    pub playlists: StateFlow<Rc<Vec<Playlist>>>,
    /// Creating playlists and adding songs to them, from any page.
    pub playlist_actions: Rc<PlaylistActions>,
    pub back: Rc<BackDispatcher>,
    // Beside the page (a wide window) it starts open; over the page (a narrow one), closed.
    pub docked_open: StateFlow<bool>,
    pub overlay_open: StateFlow<bool>,
    pub focus_search: StateFlow<u32>,
    pub refresh_requests: StateFlow<u32>,
    subscriptions: RefCell<Vec<Subscription>>,
}

impl MainViewModel {
    pub fn new(app: Rc<App>) -> Rc<MainViewModel> {
        let vm = Rc::new_cyclic(|weak: &Weak<MainViewModel>| {
            let w = weak.clone();
            let toast: Rc<dyn Fn(ToastMessage)> = Rc::new(move |m| {
                if let Some(vm) = w.upgrade() {
                    vm.show(m);
                }
            });
            let w = weak.clone();
            let on_deleted: Rc<dyn Fn(String)> = Rc::new(move |id| {
                if let Some(vm) = w.upgrade() {
                    vm.navigator.close(&Route::Playlist(id));
                }
            });
            MainViewModel {
                playlist_actions: PlaylistActions::new(app.playlists.clone(), app.repository.clone(), toast, on_deleted),
                app: app.clone(),
                navigator: Navigator::new(),
                toast: StateFlow::new(None),
                playlists: StateFlow::new(Rc::new(Vec::new())),
                back: Rc::new(BackDispatcher::default()),
                docked_open: StateFlow::new(true),
                overlay_open: StateFlow::new(false),
                focus_search: StateFlow::new(0),
                refresh_requests: StateFlow::new(0),
                subscriptions: RefCell::new(Vec::new()),
            }
        });
        vm.load_playlists();
        let mut subs = Vec::new();
        // A playlist was made, renamed or deleted (here or from a menu): the sidebar follows.
        let w = Rc::downgrade(&vm);
        subs.push(app.playlists.changes.subscribe_scoped(move |_| {
            if let Some(vm) = w.upgrade() {
                vm.load_playlists();
            }
        }));
        // Problems while feeding the queue (e.g. shuffle couldn't reach the server), and notices.
        let w = Rc::downgrade(&vm);
        subs.push(app.queue.errors.subscribe_scoped(move |e| {
            if let Some(vm) = w.upgrade() {
                vm.show_error(e.clone());
            }
        }));
        let w = Rc::downgrade(&vm);
        subs.push(app.queue.notices.subscribe_scoped(move |text| {
            if let Some(vm) = w.upgrade() {
                vm.show(ToastMessage::new(text.clone(), false));
            }
        }));
        // Your liked songs (for the hearts), fetched once you're in; a like that failed to save.
        app.favorites.refresh();
        let w = Rc::downgrade(&vm);
        subs.push(app.favorites.errors.subscribe_scoped(move |e| {
            if let Some(vm) = w.upgrade() {
                vm.show_error(e.clone());
            }
        }));
        *vm.subscriptions.borrow_mut() = subs;
        vm
    }

    pub fn show_error(&self, error: AppError) {
        self.toast.set(Some(ToastMessage::error(&error)));
    }

    pub fn show(&self, message: ToastMessage) {
        self.toast.set(Some(message));
    }

    pub fn load_playlists(self: &Rc<Self>) {
        let w = Rc::downgrade(self);
        let repository = self.app.repository.clone();
        rt::spawn(async move {
            // The pages say what went wrong; the sidebar keeps what it had.
            if let Ok(list) = repository.playlists().await
                && let Some(vm) = w.upgrade()
            {
                vm.playlists.set(Rc::new(list));
            }
        });
    }

    /// Called after [message] has been on screen; clears it unless a newer one replaced it.
    pub fn toast_shown(&self, message: &ToastMessage) {
        if self.toast.with(|t| t.as_ref() == Some(message)) {
            self.toast.set(None);
        }
    }

    pub fn sign_out(&self) {
        snapshot::forget();
        self.app.queue.clear();
        self.app.favorites.clear();
        self.app.session.sign_out();
    }

    fn panel_toggle(&self, docked: bool, open: bool) {
        if docked { self.docked_open.set(open) } else { self.overlay_open.set(open) }
    }
}

impl Drop for MainViewModel {
    fn drop(&mut self) {
        self.navigator.clear();
    }
}

thread_local! {
    /// Keyboard shortcuts for the open window, set while the signed-in app is on screen.
    static SHORTCUTS: RefCell<Option<Weak<MainViewModel>>> = const { RefCell::new(None) };
}

fn shortcuts() -> Option<Rc<MainViewModel>> {
    SHORTCUTS.with(|s| s.borrow().as_ref().and_then(Weak::upgrade))
}

/// Before the focused element sees a key: Ctrl+F, F5.
pub fn preview_key(event: &KeyEvent) -> bool {
    let Some(vm) = shortcuts() else { return false };
    if !event.down {
        return false;
    }
    match event.key {
        Key::Char('f') if event.mods.ctrl => {
            if vm.navigator.tab() != Tab::Home || vm.navigator.depth() > 1 {
                vm.navigator.select(Tab::Home);
            }
            vm.focus_search.set(vm.focus_search.get() + 1);
            true
        }
        Key::F5 => {
            vm.refresh_requests.set(vm.refresh_requests.get() + 1);
            vm.load_playlists();
            true
        }
        _ => false,
    }
}

/// Keys nothing else used: Esc, Alt+←, Space.
pub fn key(event: &KeyEvent) -> bool {
    let Some(vm) = shortcuts() else { return false };
    if !event.down {
        return false;
    }
    match event.key {
        Key::Escape => vm.back.back(),
        Key::Left if event.mods.alt => vm.back.back(),
        Key::Space if !zui::text_input_active() && !event.mods.ctrl && !event.mods.alt => {
            if vm.app.queue.state.with(|s| s.now_playing.is_some()) {
                vm.app.queue.toggle_play_pause();
            }
            true
        }
        _ => false,
    }
}

/// The mouse's back button.
pub fn back_button() -> bool {
    shortcuts().is_some_and(|vm| vm.back.back())
}

#[track_caller]
pub fn main_screen(ui: &mut Ui, app: &Rc<App>, credentials: &Credentials, on_quit: Rc<dyn Fn()>) {
    let vm: Rc<MainViewModel> = (*ui.remember(|| MainViewModel::new(app.clone()))).clone();
    let v = vm.clone();
    ui.disposable_effect(&(), move || {
        SHORTCUTS.with(|s| *s.borrow_mut() = Some(Rc::downgrade(&v)));
        Box::new(|| {
            SHORTCUTS.with(|s| *s.borrow_mut() = None);
            page_light::clear();
        })
    });
    let player = app.queue.state.get();
    let source = app.queue.source.get();
    let shuffle_starting = app.queue.starting.get();
    let liked_ids = app.favorites.ids.get();
    let up_next_actions: Rc<UpNextActions> = (*ui.remember(|| {
        let (q1, q2, q3, q4) = (app.queue.clone(), app.queue.clone(), app.queue.clone(), app.queue.clone());
        Rc::new(UpNextActions {
            on_play: Rc::new(move |k| q1.play_up_next(k)),
            on_move: Rc::new(move |from, to| q2.move_up_next(from as i32, to as i32)),
            on_remove: Rc::new(move |k| q3.remove_up_next(k)),
            on_undo: Rc::new(move |e| q4.undo_remove(&e)),
        })
    }))
    .clone();
    let playing = player.now_playing.is_some();
    let liked = player.now_playing.as_ref().is_some_and(|n| liked_ids.contains(&n.song_id));
    let toggle_like: Rc<dyn Fn()> = {
        let (q, f) = (app.queue.clone(), app.favorites.clone());
        Rc::new(move || {
            if let Some(n) = q.state.with(|s| s.now_playing.clone()) {
                f.toggle(&n.song_id);
            }
        })
    };

    ui.provide(vm.back.clone(), |ui| {
        // Back: an open menu or dialog first, then the page (like the phone's back button).
        let nav_back = vm.navigator.depth() > 1 || vm.navigator.tab() != Tab::Home;
        let v = vm.clone();
        back_handler(ui, nav_back, move || {
            v.navigator.back();
        });
        let scale = ui.scale();
        ui.box_with_constraints(Modifier::new().fill_max_size().background(colors::BLACK), Align::TOP_START, |ui, c| {
            let width = c.max_w as f32 / scale;
            let compact_sidebar = width < COMPACT_BELOW;
            // Wide windows keep Now playing beside the page; narrower ones slide it over the page.
            let docked = width >= DOCK_PANEL_FROM;
            let panel_open = if docked { vm.docked_open.get() } else { vm.overlay_open.get() };
            // Over the page, Esc (or back) closes it first.
            let v = vm.clone();
            back_handler(ui, !docked && panel_open && playing, move || v.overlay_open.set(false));
            let panel = |ui: &mut Ui, modifier: Modifier| {
                now_playing_panel(ui, &app.images, &player, liked, toggle_like.clone(), &app.queue.up_next, &up_next_actions, modifier);
            };
            ui.column(Modifier::new().fill_max_size(), Arrangement::Start, Align::TOP_START, |ui| {
                ui.row(Modifier::new().weight(1.0), Arrangement::Start, Align::TOP_START, |ui| {
                    let place = sidebar_place(&vm.navigator);
                    let playing_list = match &source {
                        QueueSource::WholeList { key } if playing => key.clone(),
                        _ => None,
                    };
                    let actions = sidebar_actions(&vm);
                    let list: Rc<LazyState> = (*ui.remember(|| Rc::new(LazyState::new(0, 0)))).clone();
                    // The bar's corner light comes and goes with the bar.
                    let corner_light = ui.animate_float(if playing { 1.0 } else { 0.0 }, if playing { motion::fade_in(420, 0) } else { motion::fade_out(260) });
                    // The page's width (the sidebar carries the page's glow on from its edge).
                    let sidebar_width = if compact_sidebar { RAIL_WIDTH } else { SIDEBAR_WIDTH };
                    let page_width = (width - sidebar_width - if docked && panel_open && playing { PANEL_WIDTH } else { 0.0 }).max(1.0);
                    sidebar(ui, &app.images, compact_sidebar, &place, &vm.playlists.get(), playing_list.as_deref(), &actions, &list, corner_light, page_width);
                    ui.boxed(Modifier::new().weight(1.0).fill_max_height(), Align::TOP_START, |ui| {
                        pages(ui, app, credentials, &vm, &player, &source, shuffle_starting, liked_ids.len() as i32, on_quit.clone());
                        // Narrow window: Now playing slides in over the page from the right.
                        if !docked {
                            let enter = Change::none().slide_h(motion::settle().with_threshold(1.0), |w| w).fade(motion::fade_in(160, 0));
                            let exit = Change::none().slide_h(motion::page().with_threshold(1.0), |w| w).fade(motion::fade_out(200));
                            ui.animated_visibility(panel_open && playing, &enter, &exit, Modifier::new().align(Align::CENTER_END), |ui| {
                                // Modifier.shadow(24.dp) clips too (clip = elevation > 0): the cover's glow stops at the edge.
                                panel(ui, Modifier::new().width(PANEL_WIDTH).shadow(24.0, Shape::Rect).clip_to_bounds());
                            });
                        }
                    });
                    if docked {
                        let enter = Change::none().size_h(motion::settle().with_threshold(1.0), -1.0).fade(motion::fade_in(220, 0));
                        let exit = Change::none().size_h(motion::settle().with_threshold(1.0), -1.0).fade(motion::fade_out(160));
                        ui.animated_visibility(panel_open && playing, &enter, &exit, Modifier::new(), |ui| {
                            panel(ui, Modifier::new().width(PANEL_WIDTH));
                        });
                    }
                });
                // The player rises into place once something is queued.
                let enter = Change::none().size_v(motion::settle().with_threshold(1.0), -1.0).fade(motion::fade_in_default());
                let exit = Change::none().size_v(motion::settle().with_threshold(1.0), -1.0).fade(motion::fade_out_default());
                ui.animated_visibility(playing, &enter, &exit, Modifier::new(), |ui| {
                    let q = app.queue.clone();
                    let (q1, q2, q3, q4) = (q.clone(), q.clone(), q.clone(), q.clone());
                    let (v1, v2) = (vm.clone(), vm.clone());
                    let (vol1, vol2) = (app.volume.clone(), app.volume.clone());
                    let actions = BarActions {
                        toggle_like: toggle_like.clone(),
                        play_pause: Rc::new(move || q1.toggle_play_pause()),
                        next: Rc::new(move || q2.skip_to_next()),
                        previous: Rc::new(move || q3.skip_to_previous(true)),
                        seek: Rc::new(move |ms| q4.seek_to(ms.max(0))),
                        toggle_panel: Rc::new(move || v1.panel_toggle(docked, !panel_open)),
                        open_song: Rc::new(move || v2.panel_toggle(docked, true)),
                        set_volume: Rc::new(move |heard, restore| vol1.set(heard, restore)),
                        toggle_mute: Rc::new(move || vol2.toggle_mute()),
                    };
                    player_bar(ui, &app.images, &player, liked, panel_open, app.volume.get(), &actions, Modifier::new());
                });
            });

            // Above everything.
            let ids = liked_ids.clone();
            let (f, v) = (app.favorites.clone(), vm.clone());
            playlist_overlays(
                ui,
                &app.images,
                &vm.playlist_actions,
                &move |id: &str| ids.contains(id),
                Rc::new(move |song| {
                    let liked = f.toggle(&song.id);
                    v.show(ToastMessage::new(if liked { "Added to Liked Songs" } else { "Removed from Liked Songs" }, false));
                }),
            );
            let v = vm.clone();
            ui.boxed(Modifier::new().fill_max_size(), Align::BOTTOM_CENTER, |ui| {
                toast(ui, vm.toast.get(), Rc::new(move |m| v.toast_shown(m)), Modifier::new().padding_bottom(if playing { BAR_HEIGHT } else { 0.0 } + 16.0));
            });
        });
    });
}

fn sidebar_actions(vm: &Rc<MainViewModel>) -> SidebarActions {
    let (v1, v2, v3, v4) = (vm.clone(), vm.clone(), vm.clone(), vm.clone());
    SidebarActions {
        select_tab: Rc::new(move |tab| v1.navigator.select(tab)),
        open: Rc::new(move |route| v2.navigator.open_top(route)),
        new_playlist: Rc::new(move || v3.playlist_actions.start_new_playlist(None)),
        playlist_menu: Rc::new(move |id, name, at| v4.playlist_actions.open_playlist_menu(id, name, Some(at))),
    }
}

/// What the sidebar lights: Liked Songs or a playlist while it's the page, else the tab.
fn sidebar_place(navigator: &Navigator) -> SidebarPlace {
    let route = navigator.current().route.clone();
    if route == Route::Liked || matches!(route, Route::Playlist(_)) { SidebarPlace::Page(route) } else { SidebarPlace::TabRoot(navigator.tab()) }
}

/// The page in the middle, sliding like the phone's: deeper over the top, back from under.
#[track_caller]
#[allow(clippy::too_many_arguments)]
fn pages(
    ui: &mut Ui,
    app: &Rc<App>,
    credentials: &Credentials,
    main: &Rc<MainViewModel>,
    player: &PlayerState,
    source: &QueueSource,
    shuffle_starting: bool,
    liked_count: i32,
    on_quit: Rc<dyn Fn()>,
) {
    let current = main.navigator.current();
    let last_move = Rc::new(Cell::new(main.navigator.last_move()));
    let scale = ui.scale();
    ui.box_with_constraints(Modifier::new().fill_max_size(), Align::TOP_START, |ui, c| {
        let wide = c.max_w as f32 / scale >= WIDE_LISTS_FROM;
        ui.provide(Rc::new(WideLists(wide)), |ui| {
            page_light::clear();
            let lm = last_move.clone();
            let key = current.id;
            ui.animated_content(
                current.clone(),
                key,
                move |_, _| {
                    let travel = motion::page().with_threshold(1.0);
                    match lm.get() {
                        // Tabs: the new page cross-fades in over the old (no dark gap between).
                        Move::Tab => ContentTransform::cross_fade(motion::cross_fade()),
                        Move::Forward => ContentTransform::new(
                            Change::none().slide_h(travel, |w| w),
                            Change::none().slide_h(travel, |w| -w / 4).fade_to(Spec::tween(220, 0, motion::fast_out_linear_in()), 0.25),
                        ),
                        Move::Back => ContentTransform::new(
                            Change::none().slide_h(travel, |w| -w / 4).fade_to(Spec::tween(220, 0, motion::linear_out_slow_in()), 0.25),
                            Change::none().slide_h(travel, |w| w),
                        )
                        .z(-1.0),
                    }
                },
                Align::TOP_START,
                Modifier::new().fill_max_size(),
                |ui, shown: &Rc<Entry>| {
                    // On screen: the sidebar carries its light on, mixed as the pages are.
                    page_light::present(ui, shown.id);
                    // Once a page has left for good (closed), let its data and scroll position go.
                    let (m, s) = (main.clone(), shown.clone());
                    ui.disposable_effect(&shown.id, move || {
                        Box::new(move || {
                            if !m.navigator.contains(&s) {
                                s.clear();
                            }
                        })
                    });
                    // Each page is kept as an image (on black: pages are never see-through),
                    // so a slide or fade copies two images a frame instead of painting two pages.
                    // Off screen, only pages you can go back to keep theirs.
                    zui::render::keep_layers_of(main.navigator.page_ids());
                    ui.boxed(Modifier::new().fill_max_size().cached_layer_of(true, shown.id), Align::TOP_START, |ui| {
                        ui.provide(shown.clone(), |ui| {
                            page(ui, shown, app, credentials, main, player, source, shuffle_starting, liked_count, on_quit.clone());
                        });
                    });
                },
            );
        });
    });
}

#[track_caller]
#[allow(clippy::too_many_arguments)]
fn page(
    ui: &mut Ui,
    entry: &Rc<Entry>,
    app: &Rc<App>,
    credentials: &Credentials,
    main: &Rc<MainViewModel>,
    player: &PlayerState,
    source: &QueueSource,
    shuffle_starting: bool,
    liked_count: i32,
    on_quit: Rc<dyn Fn()>,
) {
    let show_error: Rc<dyn Fn(AppError)> = {
        let w = Rc::downgrade(main);
        Rc::new(move |e| {
            if let Some(vm) = w.upgrade() {
                vm.show_error(e);
            }
        })
    };
    let sign_out: Rc<dyn Fn()> = {
        let m = main.clone();
        Rc::new(move || m.sign_out())
    };
    let open: Rc<dyn Fn(Route)> = {
        let m = main.clone();
        Rc::new(move |r| m.navigator.open(r))
    };
    let actions = main.playlist_actions.clone();
    match &entry.route {
        Route::Home => {
            let vm: Rc<HomeViewModel> = (*kept(ui, "vm", || {
                let account = snapshot::account_of(&credentials.username, &credentials.server_url);
                HomeViewModel::new(app.repository.clone(), app.queue.clone(), app.images.clone(), app.session.clone(), account, show_error)
            }))
            .clone();
            let (a, o) = (actions.clone(), open.clone());
            home_screen(
                ui,
                &app.images,
                &vm,
                HomeProps {
                    player: player.clone(),
                    source: source.clone(),
                    shuffle_starting,
                    username: credentials.username.clone(),
                    server: credentials.server_url.clone(),
                    on_song_more: Rc::new(move |song, at| a.open_song_menu(song, None, at)),
                    on_open_album: Rc::new(move |id| o(Route::Album(id))),
                    on_sign_out: sign_out,
                    on_quit,
                    bottom_padding: PAGE_BOTTOM,
                    scroll_to_top: main.navigator.scroll_to_top(),
                    focus_search: main.focus_search.get(),
                    refresh_requests: main.refresh_requests.get(),
                },
            );
        }
        Route::Library => {
            let vm: Rc<LibraryViewModel> = (*kept(ui, "vm", || LibraryViewModel::new(app.repository.clone(), &app.playlists, show_error))).clone();
            let (a1, a2) = (actions.clone(), actions.clone());
            library_screen(
                ui,
                &app.images,
                &vm,
                LibraryProps {
                    on_open: open,
                    on_new_playlist: Rc::new(move || a1.start_new_playlist(None)),
                    on_playlist_menu: Rc::new(move |id, name, at| a2.open_playlist_menu(id, name, Some(at))),
                    liked_count,
                    on_sign_out: sign_out,
                    bottom_padding: PAGE_BOTTOM,
                    scroll_to_top: main.navigator.scroll_to_top(),
                    refresh_requests: main.refresh_requests.get(),
                },
            );
        }
        route => {
            let vm: Rc<CollectionViewModel> = (*kept(ui, "vm", || {
                CollectionViewModel::new(route.clone(), app.repository.clone(), app.queue.clone(), &app.playlists, app.favorites.clone(), show_error)
            }))
            .clone();
            let (a1, a2) = (actions.clone(), actions.clone());
            collection_screen(
                ui,
                &app.images,
                &app.accents,
                &vm,
                CollectionProps {
                    route: route.clone(),
                    player: player.clone(),
                    source: source.clone(),
                    shuffle_starting,
                    on_open: open,
                    on_song_more: Rc::new(move |song, spot, at| a1.open_song_menu(song, spot, at)),
                    on_playlist_menu: Rc::new(move |id, name, at| a2.open_playlist_menu(id, name, at)),
                    on_sign_out: sign_out,
                    bottom_padding: PAGE_BOTTOM,
                },
            );
        }
    }
}
