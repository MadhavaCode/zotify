//! The login form's state (LoginViewModel.kt).

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use zotify_core::data::credentials::{Credentials, normalize_server_url};
use zotify_core::data::repository::MusicRepository;
use zotify_core::data::session_store::SessionStore;
use zrt::rt::{self, Job};
use zui::textfield::TextFieldState;
use zui::ui::State;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoginUiState {
    pub loading: bool,
    /// The server is slow to answer (its drive is probably spinning up).
    pub slow: bool,
    pub error: Option<String>,
    /// Goes up on every failure; the form shakes when it changes.
    pub failures: u32,
}

pub struct LoginViewModel {
    session: Rc<SessionStore>,
    repository: Rc<MusicRepository>,
    pub server: Rc<TextFieldState>,
    pub username: Rc<TextFieldState>,
    pub password: Rc<TextFieldState>,
    pub state: State<LoginUiState>,
    job: RefCell<Option<Job>>,
}

impl Drop for LoginViewModel {
    fn drop(&mut self) {
        if let Some(job) = self.job.borrow_mut().take() {
            job.cancel();
        }
    }
}

impl LoginViewModel {
    pub fn new(session: Rc<SessionStore>, repository: Rc<MusicRepository>, initial_server: &str, initial_username: &str) -> Rc<LoginViewModel> {
        let vm = Rc::new(LoginViewModel {
            session,
            repository,
            server: TextFieldState::new(initial_server),
            username: TextFieldState::new(initial_username),
            password: TextFieldState::new(""),
            state: State::new(LoginUiState::default()),
            job: RefCell::new(None),
        });
        // Typing again clears the last error.
        for field in [&vm.server, &vm.username, &vm.password] {
            let me: Weak<LoginViewModel> = Rc::downgrade(&vm);
            field.text.subscribe(move |_| {
                if let Some(me) = me.upgrade()
                    && me.state.with(|s| s.error.is_some())
                {
                    me.state.update(|s| LoginUiState { error: None, ..s.clone() });
                }
            });
        }
        vm
    }

    pub fn submit(self: &Rc<Self>) {
        if self.state.with(|s| s.loading) {
            return;
        }
        let Some(server_url) = normalize_server_url(&self.server.get()) else {
            return self.fail("Enter a server address, like http://192.168.1.20:4533");
        };
        let user = self.username.get().trim().to_string();
        if user.is_empty() {
            return self.fail("Enter your username");
        }
        let pass = self.password.get();
        if pass.is_empty() {
            return self.fail("Enter your password");
        }
        let credentials = Credentials { server_url, username: user, password: pass };
        self.state.update(|s| LoginUiState { loading: true, slow: false, error: None, ..s.clone() });
        let me = self.clone();
        let job = rt::spawn(async move {
            let state = me.state.clone();
            let slow_hint = rt::spawn(async move {
                rt::sleep_ms(3_500).await;
                state.update(|s| LoginUiState { slow: true, ..s.clone() });
            });
            match me.repository.check_login(credentials.clone()).await {
                // The app switches to the library on its own.
                Ok(()) => match me.session.save(credentials) {
                    Ok(()) => me.password.clear(),
                    Err(_) => me.fail("Couldn't save your login"),
                },
                Err(e) => me.fail(e.summary()),
            }
            slow_hint.cancel();
            me.state.update(|s| LoginUiState { loading: false, slow: false, ..s.clone() });
        });
        *self.job.borrow_mut() = Some(job);
    }

    fn fail(&self, message: &str) {
        self.state.update(|s| LoginUiState { loading: false, slow: false, error: Some(message.to_string()), failures: s.failures + 1 });
    }
}
