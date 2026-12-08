//! Subsonic calls over HTTP: auth added to every request (u, s = new random salt,
//! t = md5(password + salt), v, c, f); the password itself is never sent.
//!
//! Requests run on worker threads ([`rt::blocking`]); their results come back to the main
//! thread. Every failure comes out as an [`AppError`].

use std::time::Duration;

use md5::{Digest, Md5};

use crate::data::credentials::{Credentials, parse_url};
use crate::data::error::{AppError, from_http, subsonic_error};
use crate::data::models::{SubsonicEnvelope, SubsonicResponse};
use crate::data::network::network_problem;
use crate::data::urls::{self, query_encode};
use crate::rt::{self, Priority};

pub const API_VERSION: &str = "1.16.1";

/// Navidrome tells players apart by this name; the phone is "zotify".
pub const CLIENT_NAME: &str = "zotify-linux";

/// The biggest reply read (a library's artists, a long queue).
const MAX_BODY: u64 = 64 * 1024 * 1024;

pub fn md5_hex(text: &str) -> String {
    let digest = Md5::digest(text.as_bytes());
    hex(&digest)
}

pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// 8 random bytes as 16 lowercase hex characters, new for every request.
pub fn new_salt() -> String {
    let mut bytes = [0u8; 8];
    random_bytes(&mut bytes);
    hex(&bytes)
}

/// Fills [buf] from the system's cryptographic random source.
pub fn random_bytes(buf: &mut [u8]) {
    if getrandom::fill(buf).is_err() {
        // The kernel's source can't fail on Linux once booted; never leave the bytes predictable.
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        for (i, byte) in buf.iter_mut().enumerate() {
            *byte = (seed >> ((i % 16) * 8)) as u8 ^ (i as u8).wrapping_mul(151);
        }
    }
}

/// [url] (on the placeholder host) pointed at the real server, with fresh auth added.
pub fn sign(url: &str, credentials: &Credentials) -> Option<String> {
    let placeholder = parse_url(url)?;
    let mut server = parse_url(&credentials.server_url)?;
    let salt = new_salt();
    server.path = format!("{}{}", server.path.trim_end_matches('/'), placeholder.path);
    let mut query = placeholder.query.unwrap_or_default();
    let auth = [
        ("u", credentials.username.clone()),
        ("s", salt.clone()),
        ("t", md5_hex(&format!("{}{}", credentials.password, salt))),
        ("v", API_VERSION.to_string()),
        ("c", CLIENT_NAME.to_string()),
        ("f", "json".to_string()),
    ];
    for (name, value) in auth {
        if !query.is_empty() {
            query.push('&');
        }
        query.push_str(name);
        query.push('=');
        query.push_str(&query_encode(&value));
    }
    server.query = Some(query);
    Some(server.to_url_string())
}

/// One client for API calls and cover art. Long timeouts: the server's drive spins down.
pub fn http_agent() -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_per_read(Some(Duration::from_secs(45)))
        .timeout_per_write(Some(Duration::from_secs(15)))
        .http_status_as_error(true)
        .user_agent("Zotify")
        .tls_config(tls_config())
        .build();
    ureq::Agent::new_with_config(config)
}

/// https with rustls on ring (ureq would otherwise look for aws-lc-rs, which isn't built in).
/// rustls marks ring's provider deprecated only because it has no post-quantum key exchange;
/// aws-lc-rs has it but adds 2.1 MB, over the install-size ceiling (T9). The home server is
/// plain http inside Tailscale; https is for other servers. Revisit if rustls drops ring.
#[allow(deprecated)]
pub fn tls_config() -> ureq::tls::TlsConfig {
    ureq::tls::TlsConfig::builder().unversioned_rustls_crypto_provider(std::sync::Arc::new(rustls::crypto::ring::default_provider())).build()
}

/// The query parameters of a call, in order (repeated names for lists).
pub type Params = Vec<(&'static str, String)>;

/// Builds the placeholder URL for [call] with [params] (Retrofit's @Query encoding).
pub fn call_url(call: &str, params: &Params) -> String {
    let mut url = format!("{}{call}", urls::BASE);
    let mut first = true;
    for (name, value) in params {
        url.push(if first { '?' } else { '&' });
        first = false;
        url.push_str(name);
        url.push('=');
        url.push_str(&query_encode(value));
    }
    url
}

/// Runs one request on this thread (a worker): checks the network, signs, sends, decodes.
pub fn execute(agent: &ureq::Agent, credentials: &Credentials, call: &str, params: &Params, form: Option<&Params>) -> Result<SubsonicResponse, AppError> {
    if let Some(problem) = network_problem(&credentials.host()) {
        return Err(problem);
    }
    let url = sign(&call_url(call, params), credentials).ok_or(AppError::NotAServer)?;
    let result = match form {
        None => agent.get(&url).call(),
        Some(fields) => agent.post(&url).send_form(fields.iter().map(|(k, v)| (*k, v.as_str()))),
    };
    let mut response = result.map_err(|e| from_http(&e))?;
    let bytes = response.body_mut().with_config().limit(MAX_BODY).read_to_vec().map_err(|e| from_http(&e))?;
    let envelope: SubsonicEnvelope = serde_json::from_slice(&bytes).map_err(|_| AppError::NotAServer)?;
    let response = envelope.response;
    if response.status != "ok" {
        let (code, message) = response.error.as_ref().map(|e| (e.code.unwrap_or(0), e.message.clone())).unwrap_or((0, None));
        return Err(subsonic_error(code, message.as_deref()));
    }
    Ok(response)
}

/// The Subsonic API for the main thread: each call runs on a worker and is awaited here.
#[derive(Clone)]
pub struct Api {
    agent: ureq::Agent,
    credentials: std::rc::Rc<dyn Fn() -> Option<Credentials>>,
}

impl Api {
    pub fn new(agent: ureq::Agent, credentials: impl Fn() -> Option<Credentials> + 'static) -> Self {
        Api { agent, credentials: std::rc::Rc::new(credentials) }
    }

    pub fn agent(&self) -> &ureq::Agent {
        &self.agent
    }

    pub fn current_credentials(&self) -> Option<Credentials> {
        (self.credentials)()
    }

    /// GET [call] with [params]. [with] tests a login before it is saved.
    pub async fn get(&self, call: &'static str, params: Params, with: Option<Credentials>, priority: Priority) -> Result<SubsonicResponse, AppError> {
        self.request(call, params, None, with, priority).await
    }

    /// POST [call] as a form (a long queue or note doesn't fit in a URL).
    pub async fn post(&self, call: &'static str, fields: Params, priority: Priority) -> Result<SubsonicResponse, AppError> {
        self.request(call, Vec::new(), Some(fields), None, priority).await
    }

    async fn request(
        &self,
        call: &'static str,
        params: Params,
        form: Option<Params>,
        with: Option<Credentials>,
        priority: Priority,
    ) -> Result<SubsonicResponse, AppError> {
        let credentials = with.or_else(|| self.current_credentials()).ok_or(AppError::SignedOut)?;
        let agent = self.agent.clone();
        rt::blocking(priority, move || execute(&agent, &credentials, call, &params, form.as_ref())).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn creds() -> Credentials {
        Credentials { server_url: "http://host:4533".into(), username: "me you".into(), password: "pw".into() }
    }

    #[test]
    fn md5_is_lowercase_hex() {
        assert_eq!(md5_hex("sesame"), "c8dae1c50e092f3d877192fc555b1dcf");
    }

    #[test]
    fn salt_is_16_hex() {
        let salt = new_salt();
        assert_eq!(salt.len(), 16);
        assert!(salt.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        assert_ne!(salt, new_salt());
    }

    #[test]
    fn signs_onto_the_server() {
        let url = sign(&urls::stream("a b"), &creds()).unwrap();
        assert!(url.starts_with("http://host:4533/rest/stream?id=a+b&format=raw&u=me%20you&s="));
        assert!(url.contains("&v=1.16.1&c=zotify-linux&f=json"));
        assert!(!url.contains("pw"));
    }

    #[test]
    fn call_urls_repeat_lists() {
        let params: Params = vec![("id", "1".into()), ("id", "2".into()), ("name", "A&B".into())];
        assert_eq!(call_url("createPlaylist", &params), "http://server.zotify.invalid/rest/createPlaylist?id=1&id=2&name=A%26B");
    }
}
