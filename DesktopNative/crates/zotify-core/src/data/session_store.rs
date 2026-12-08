//! Saves the login in ~/.config/zotify-desktop (DataStore's file, as the Kotlin app does).
//! The password is encrypted with [password_cipher].

use std::fs;
use std::path::PathBuf;

use crate::data::credentials::Credentials;
use crate::data::datastore::{self, Entry};
use crate::data::password_cipher;
use crate::dirs;
use crate::flow::StateFlow;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionState {
    Loading,
    /// Not logged in. Remembers the last server and username to prefill the form.
    LoggedOut {
        last_server_url: String,
        last_username: String,
    },
    LoggedIn(Credentials),
}

const SERVER_URL: &str = "server_url";
const USERNAME: &str = "username";
const PASSWORD: &str = "password_encrypted";

pub struct SessionStore {
    pub state: StateFlow<SessionState>,
    default_server_url: String,
}

fn file() -> PathBuf {
    dirs::config().join("session.preferences_pb")
}

fn read_entries() -> Vec<Entry> {
    fs::read(file()).ok().and_then(|b| datastore::decode(&b)).unwrap_or_default()
}

fn get(entries: &[Entry], key: &str) -> Option<String> {
    entries.iter().find(|e| e.key == key).and_then(|e| datastore::string_value(&e.value))
}

fn write_entries(entries: &[Entry]) -> std::io::Result<()> {
    dirs::write_atomic(&file(), &datastore::encode(entries))
}

impl SessionStore {
    /// Reads the saved login at once (a small file): the app never shows "loading" for it.
    pub fn new(default_server_url: &str) -> Self {
        let store = SessionStore { state: StateFlow::new(SessionState::Loading), default_server_url: default_server_url.to_string() };
        store.state.set(store.load());
        store
    }

    /// The current login, or None when logged out.
    pub fn current_credentials(&self) -> Option<Credentials> {
        match self.state.get() {
            SessionState::LoggedIn(credentials) => Some(credentials),
            SessionState::LoggedOut { .. } => None,
            SessionState::Loading => match self.load() {
                SessionState::LoggedIn(credentials) => Some(credentials),
                _ => None,
            },
        }
    }

    pub fn is_signed_in(&self) -> bool {
        matches!(self.state.get(), SessionState::LoggedIn(_))
    }

    pub fn save(&self, credentials: Credentials) -> std::io::Result<()> {
        let encrypted = password_cipher::encrypt(&credentials.password).ok_or_else(|| std::io::Error::other("couldn't encrypt the password"))?;
        let mut entries = read_entries();
        for (key, value) in [(SERVER_URL, credentials.server_url.as_str()), (USERNAME, credentials.username.as_str()), (PASSWORD, encrypted.as_str())] {
            let message = datastore::string_message(value);
            match entries.iter_mut().find(|e| e.key == key) {
                Some(entry) => entry.value = message,
                None => entries.push(Entry { key: key.to_string(), value: message }),
            }
        }
        write_entries(&entries)?;
        self.state.set(SessionState::LoggedIn(credentials));
        Ok(())
    }

    /// Signs out but keeps the server and username so the form is prefilled next time.
    pub fn sign_out(&self) {
        let current = self.current_credentials();
        let mut entries = read_entries();
        entries.retain(|e| e.key != PASSWORD);
        if let Err(e) = write_entries(&entries) {
            eprintln!("Couldn't save the sign-out: {e}");
        }
        self.state.set(SessionState::LoggedOut {
            last_server_url: current.as_ref().map(|c| c.server_url.clone()).unwrap_or_else(|| self.default_server_url.clone()),
            last_username: current.map(|c| c.username).unwrap_or_default(),
        });
    }

    fn load(&self) -> SessionState {
        let entries = read_entries();
        let server = get(&entries, SERVER_URL);
        let username = get(&entries, USERNAME);
        let password = get(&entries, PASSWORD).and_then(|p| password_cipher::decrypt(&p));
        match (server, username, password) {
            (Some(server_url), Some(username), Some(password)) => SessionState::LoggedIn(Credentials { server_url, username, password }),
            (server, username, _) => SessionState::LoggedOut {
                last_server_url: server.unwrap_or_else(|| self.default_server_url.clone()),
                last_username: username.unwrap_or_default(),
            },
        }
    }
}
