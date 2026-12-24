//! Address of a Moonraker server from which the WebSocket and HTTP URLs are derived.

use thiserror::Error;

const HTTP_PORT: u16 = 80;
const HTTPS_PORT: u16 = 443;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    secure: bool,
    authority: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid Moonraker address '{0}', expected e.g. http://printer.local:7125")]
pub struct InvalidEndpoint(String);

impl Endpoint {
    /// Accepts `host[:port]`, `http(s)://host[:port]` and `ws(s)://host[:port]/websocket`.
    pub fn parse(address: &str) -> Result<Self, InvalidEndpoint> {
        let trimmed = address.trim();
        let (secure, rest) = match trimmed.split_once("://") {
            Some(("http" | "ws", rest)) => (false, rest),
            Some(("https" | "wss", rest)) => (true, rest),
            Some(_) => return Err(InvalidEndpoint(address.to_owned())),
            None => (false, trimmed),
        };
        let authority = rest.split('/').next().unwrap_or_default();
        if authority.is_empty() || authority.contains(char::is_whitespace) {
            return Err(InvalidEndpoint(address.to_owned()));
        }
        Ok(Self { secure, authority: authority.to_owned() })
    }

    /// With the host written as the HTTP client writes it (lower case, no default port): both send it as the `Host`
    /// header, and Moonraker takes a one-time token only with the `Host` it was issued for (`authorization.py`,
    /// `_check_oneshot_token`).
    pub fn websocket_url(&self) -> String {
        let scheme = if self.secure { "wss" } else { "ws" };
        format!("{scheme}://{}/websocket", self.host_header().unwrap_or_else(|| self.authority.clone()))
    }

    fn host_header(&self) -> Option<String> {
        let url = reqwest::Url::parse(&self.http_url("")).ok()?;
        let host = url.host_str()?;
        Some(url.port().map_or_else(|| host.to_owned(), |port| format!("{host}:{port}")))
    }

    pub fn http_url(&self, path: &str) -> String {
        let scheme = if self.secure { "https" } else { "http" };
        format!("{scheme}://{}/{}", self.authority, path.trim_start_matches('/'))
    }

    /// The HTTP URL of a file path below the server, each segment percent-encoded, with a one-time token if given.
    pub fn download_url(&self, path: &str, token: Option<&str>) -> Result<reqwest::Url, String> {
        let mut url = reqwest::Url::parse(&self.http_url("")).map_err(|error| error.to_string())?;
        url.path_segments_mut()
            .expect("an http URL has path segments")
            .pop_if_empty()
            .extend(path.trim_start_matches('/').split('/'));
        if let Some(token) = token {
            url.query_pairs_mut().append_pair("token", token);
        }
        Ok(url)
    }

    /// Canonical form for display and settings.
    pub fn display(&self) -> String {
        self.http_url("").trim_end_matches('/').to_owned()
    }

    /// `https://` or `wss://`: the connection uses TLS.
    pub fn is_secure(&self) -> bool {
        self.secure
    }

    /// The host name or IP address, without port and brackets.
    pub fn host(&self) -> &str {
        match self.authority.strip_prefix('[') {
            Some(bracketed) => bracketed.split(']').next().unwrap_or_default(),
            None => self.authority.rsplit_once(':').map_or(self.authority.as_str(), |(host, _)| host),
        }
    }

    /// `host:port` to open a TCP connection to, with the default port of the scheme when the address has none.
    pub fn socket_address(&self) -> String {
        let has_port = match self.authority.rsplit_once(']') {
            Some((_, rest)) => rest.starts_with(':'),
            None => self.authority.contains(':'),
        };
        if has_port {
            return self.authority.clone();
        }
        let port = if self.secure { HTTPS_PORT } else { HTTP_PORT };
        format!("{}:{port}", self.authority)
    }

    /// Moonraker runs on this machine, so local settings (e.g. the network) belong to the printer host.
    pub fn is_local(&self) -> bool {
        let host = self.host();
        host.eq_ignore_ascii_case("localhost")
            || host.parse::<std::net::IpAddr>().is_ok_and(|address| address.is_loopback())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_urls_from_plain_host() {
        let endpoint = Endpoint::parse("printer.local:7125").unwrap();

        assert_eq!(endpoint.websocket_url(), "ws://printer.local:7125/websocket");
        assert_eq!(
            endpoint.http_url("/server/files/gcodes/a.png"),
            "http://printer.local:7125/server/files/gcodes/a.png"
        );
        assert_eq!(endpoint.display(), "http://printer.local:7125");
    }

    #[test]
    fn download_url_encodes_the_path_and_the_token() {
        let endpoint = Endpoint::parse("printer.local:7125").unwrap();

        assert_eq!(
            endpoint.download_url("server/files/gcodes/my parts/.thumbs/a#1.png", Some("A b+")).unwrap().as_str(),
            "http://printer.local:7125/server/files/gcodes/my%20parts/.thumbs/a%231.png?token=A+b%2B"
        );
        assert_eq!(
            endpoint.download_url("server/files/gcodes/a.png", None).unwrap().as_str(),
            "http://printer.local:7125/server/files/gcodes/a.png"
        );
    }

    #[test]
    fn accepts_websocket_and_secure_urls() {
        assert_eq!(Endpoint::parse("ws://10.0.0.2/websocket").unwrap().display(), "http://10.0.0.2");
        assert_eq!(Endpoint::parse("https://pi").unwrap().websocket_url(), "wss://pi/websocket");
    }

    #[test]
    fn the_websocket_names_the_host_like_the_http_client() {
        let cases = [
            ("http://Voron.local:7125", "ws://voron.local:7125/websocket"),
            ("http://pi:80", "ws://pi/websocket"),
            ("https://pi:443", "wss://pi/websocket"),
            ("https://pi:80", "wss://pi:80/websocket"),
            ("http://[FE80::1]:7125", "ws://[fe80::1]:7125/websocket"),
            ("http://[::1]:80", "ws://[::1]/websocket"),
        ];
        for (address, websocket) in cases {
            let endpoint = Endpoint::parse(address).unwrap();
            assert_eq!(endpoint.websocket_url(), websocket, "{address}");
            // The key of the settings and credentials stays as the user wrote it.
            assert_eq!(endpoint.display(), address);
        }
    }

    #[test]
    fn rejects_unknown_scheme_and_empty_host() {
        assert!(Endpoint::parse("ftp://pi").is_err());
        assert!(Endpoint::parse("http://").is_err());
        assert!(Endpoint::parse("  ").is_err());
    }

    #[test]
    fn recognizes_local_hosts() {
        for address in ["http://127.0.0.1:7125", "localhost", "LOCALHOST:80", "http://[::1]:7125", "127.0.1.1"] {
            assert!(Endpoint::parse(address).unwrap().is_local(), "{address}");
        }
        for address in ["http://printer.local:7125", "192.168.1.5", "http://[fe80::1]:7125"] {
            assert!(!Endpoint::parse(address).unwrap().is_local(), "{address}");
        }
    }

    #[test]
    fn socket_address_adds_the_default_port_of_the_scheme() {
        let cases = [
            ("voron.local:7125", "voron.local", "voron.local:7125"),
            ("http://voron.local", "voron.local", "voron.local:80"),
            ("https://voron.local", "voron.local", "voron.local:443"),
            ("http://[::1]:7125", "::1", "[::1]:7125"),
            ("http://[::1]", "::1", "[::1]:80"),
        ];
        for (address, host, socket) in cases {
            let endpoint = Endpoint::parse(address).unwrap();
            assert_eq!(endpoint.host(), host, "{address}");
            assert_eq!(endpoint.socket_address(), socket, "{address}");
        }
    }
}
