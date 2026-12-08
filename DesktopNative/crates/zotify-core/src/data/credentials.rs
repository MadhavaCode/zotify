//! A saved login, and turning what the user typed into a clean server address.

/// A saved login. [server_url] is normalized, e.g. "http://192.168.1.20:4533".
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    pub server_url: String,
    pub username: String,
    pub password: String,
}

// Keep the password out of logs.
impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Credentials(serverUrl={}, username={})", self.server_url, self.username)
    }
}

impl Credentials {
    /// The server's host (for the network check).
    pub fn host(&self) -> String {
        parse_url(&self.server_url).map(|u| u.host).unwrap_or_default()
    }
}

/// An http(s) URL taken apart the way OkHttp's HttpUrl does (the parts Zotify needs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Url {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    /// Starts with '/'; percent-encoded as typed.
    pub path: String,
    pub query: Option<String>,
}

impl Url {
    pub fn default_port(&self) -> u16 {
        if self.scheme == "https" { 443 } else { 80 }
    }

    /// Like HttpUrl.toString(): lowercase scheme and host, the port only if it isn't the default.
    pub fn to_url_string(&self) -> String {
        let host = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        let mut out = format!("{}://{}", self.scheme, host);
        if self.port != self.default_port() {
            out.push_str(&format!(":{}", self.port));
        }
        out.push_str(&self.path);
        if let Some(query) = &self.query {
            out.push('?');
            out.push_str(query);
        }
        out
    }
}

/// Parses an absolute http or https URL (null for anything else), like `toHttpUrlOrNull`.
pub fn parse_url(text: &str) -> Option<Url> {
    let text = text.trim();
    let (scheme, rest) = text.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let mut tail = &rest[end..];
    if let Some(hash) = tail.find('#') {
        tail = &tail[..hash];
    }
    let (path, query) = match tail.split_once('?') {
        Some((p, q)) => (p, Some(q.to_string())),
        None => (tail, None),
    };
    let authority = authority.rsplit_once('@').map(|(_, h)| h).unwrap_or(authority);
    let (host, port) = if let Some(stripped) = authority.strip_prefix('[') {
        let close = stripped.find(']')?;
        let host = &stripped[..close];
        let after = &stripped[close + 1..];
        let port = match after.strip_prefix(':') {
            Some(p) if !p.is_empty() => Some(p.parse::<u16>().ok()?),
            Some(_) => None,
            None if after.is_empty() => None,
            None => return None,
        };
        (host.to_ascii_lowercase(), port)
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => {
                let port = if p.is_empty() { None } else { Some(p.parse::<u16>().ok()?) };
                (h.to_ascii_lowercase(), port)
            }
            None => (authority.to_ascii_lowercase(), None),
        }
    };
    if host.is_empty() || port == Some(0) {
        return None;
    }
    if !host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '%') || !c.is_ascii()) {
        return None;
    }
    let default = if scheme == "https" { 443 } else { 80 };
    let path = if path.is_empty() { "/".to_string() } else { path.to_string() };
    Some(Url { scheme, host, port: port.unwrap_or(default), path, query })
}

/// Turns whatever the user typed into a clean base URL, or None if it isn't one.
/// Accepts "192.168.1.20:4533", "http://host:4533/", "http://host:4533/rest", etc.
pub fn normalize_server_url(input: &str) -> Option<String> {
    let mut text = input.trim().to_string();
    if text.is_empty() {
        return None;
    }
    if !text.contains("://") {
        text = format!("http://{text}");
    }
    let trimmed = text.trim_end_matches('/').to_string();
    let text = trimmed.strip_suffix("/rest").map(str::to_string).unwrap_or(trimmed);
    let url = parse_url(&text)?;
    Some(url.to_url_string().trim_end_matches('/').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes() {
        assert_eq!(normalize_server_url("192.168.1.20:4533").as_deref(), Some("http://192.168.1.20:4533"));
        assert_eq!(normalize_server_url(" http://Host:4533/ ").as_deref(), Some("http://host:4533"));
        assert_eq!(normalize_server_url("http://host:4533/rest").as_deref(), Some("http://host:4533"));
        assert_eq!(normalize_server_url("http://host:4533/rest/").as_deref(), Some("http://host:4533"));
        assert_eq!(normalize_server_url("https://music.example.com").as_deref(), Some("https://music.example.com"));
        assert_eq!(normalize_server_url("http://host:80").as_deref(), Some("http://host"));
        assert_eq!(normalize_server_url("http://host/navidrome/").as_deref(), Some("http://host/navidrome"));
        assert_eq!(normalize_server_url(""), None);
        assert_eq!(normalize_server_url("ftp://host"), None);
        assert_eq!(normalize_server_url("http://"), None);
        assert_eq!(normalize_server_url("http://host:99999"), None);
    }
}
