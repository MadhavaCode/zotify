//! Shows the login screen or the app, depending on whether a login is saved (ZotifyRoot.kt).

use std::rc::Rc;

use zotify_core::data::session_store::SessionState;
use zui::anim::{Easing, Spec};
use zui::modifier::{Align, Modifier};
use zui::transition::{Change, ContentTransform};
use zui::ui::Ui;

use crate::app::App;
use crate::ui::components::accent::{Accent, artwork_accent};
use crate::ui::login::{LoginViewModel, login_screen};
use crate::ui::main_screen::main_screen;
use crate::ui::theme::{colors, motion};

fn kind(state: &SessionState) -> u64 {
    match state {
        SessionState::Loading => 0,
        SessionState::LoggedOut { .. } => 1,
        SessionState::LoggedIn(_) => 2,
    }
}

#[track_caller]
pub fn zotify_root(ui: &mut Ui, app: &Rc<App>, on_quit: Rc<dyn Fn()>) {
    app.images.begin_build();
    let session = app.session.state.get();
    // The accent follows the playing song's cover; the next and previous covers are worked out
    // ahead, so a song change recolours at once.
    let player = app.queue.state.get();
    let accent = artwork_accent(
        ui,
        &app.accents,
        player.now_playing.as_ref().and_then(|n| n.cover_art_id.as_deref()),
        &[player.next_cover_art_id.clone(), player.previous_cover_art_id.clone()],
    );
    ui.provide(Rc::new(Accent(accent)), |ui| {
        let key = kind(&session);
        ui.animated_content(
            session,
            key,
            |initial, target| match (initial, target) {
                // Leaving the splash: just a quick fade, nothing to wait for.
                (SessionState::Loading, _) => {
                    ContentTransform::new(Change::none().fade(motion::fade_in(180, 0)), Change::none().fade(Spec::tween(0, 0, Easing::Linear)))
                }
                // Signing in: the login moves on past you as the app comes forward.
                (_, SessionState::LoggedIn(_)) => ContentTransform::new(
                    Change::none().fade(motion::fade_in(320, 60)).scale(motion::settle(), 0.94),
                    Change::none().fade(motion::fade_out(160)).scale(motion::settle(), 1.04),
                ),
                // Signing out: the app sinks back; the login brings itself in.
                _ => ContentTransform::new(
                    Change::none().fade(motion::fade_in(200, 80)),
                    Change::none().fade(motion::fade_out(200)).scale(motion::settle(), 0.94),
                ),
            },
            Align::TOP_START,
            Modifier::new().fill_max_size().background(colors::BLACK),
            |ui, current| {
                // Each time a screen appears it gets fresh state, so nothing from a previous
                // sign-in, like a typed password, lingers.
                match current {
                    SessionState::Loading => {
                        ui.leaf(Modifier::new().fill_max_size().background(colors::BLACK));
                    }
                    SessionState::LoggedOut { last_server_url, last_username } => {
                        let vm: Rc<LoginViewModel> =
                            (*ui.remember(|| LoginViewModel::new(app.session.clone(), app.repository.clone(), last_server_url, last_username))).clone();
                        login_screen(ui, &vm);
                    }
                    SessionState::LoggedIn(credentials) => main_screen(ui, app, credentials, on_quit.clone()),
                }
            },
        );
    });
}
