//! The server's guards: loopback only, per-process keys, Host/Origin/Sec-Fetch-Site checks,
//! CSRF rules and security headers.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use axum::extract::{Request, State};
use axum::http::header::{self, HeaderMap, HeaderName, HeaderValue};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use manager_protocol::{ErrorKind, KEY_HEADER, routes};

use crate::error::Failure;
use crate::{AppState, ServeError};

/// Refuses every address but `127.0.0.1`: the server must not be reachable from another
/// machine, nor through another interface (`0.0.0.0`, a LAN address, `::`, `::1`…).
pub fn check_address(addr: &SocketAddr) -> Result<(), ServeError> {
    if addr.ip() == IpAddr::V4(Ipv4Addr::LOCALHOST) {
        Ok(())
    } else {
        Err(ServeError::NotLoopback(*addr))
    }
}

/// 32 random bytes, hex.
pub(crate) fn random_hex() -> Result<String, ServeError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| ServeError::Random(e.to_string()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Compares two secrets in time independent of where they differ.
fn same(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The per-process secrets: the one-time launch token and the API key it is exchanged for.
pub(crate) struct Keys {
    launch: Mutex<Option<String>>,
    key: String,
}

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Keys { <redacted> }")
    }
}

impl Keys {
    pub(crate) fn new(launch: String, key: String) -> Self {
        Keys {
            launch: Mutex::new(Some(launch)),
            key,
        }
    }

    /// The API key, if `token` is the launch token and it was not used yet (it is used up).
    pub(crate) fn exchange(&self, token: &str) -> Option<String> {
        let mut launch = self.launch.lock().unwrap_or_else(|e| e.into_inner());
        match launch.as_deref() {
            Some(t) if same(t.as_bytes(), token.as_bytes()) => {
                *launch = None;
                Some(self.key.clone())
            }
            _ => None,
        }
    }

    /// Whether `key` is the API key.
    pub(crate) fn check(&self, key: &str) -> bool {
        same(self.key.as_bytes(), key.as_bytes())
    }
}

fn header<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

fn refuse(status: StatusCode, kind: ErrorKind, message: &str) -> Response {
    Failure::new(status, kind, message).into_response()
}

/// Content Security Policy of every answer: scripts and styles from this origin only (no
/// inline script), WASM allowed, no framing, requests to this origin only.
const CSP: &str = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; \
    img-src 'self' data:; font-src 'self'; connect-src 'self'; manifest-src 'self'; \
    base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

/// Every request goes through this:
///
/// 1. `Host` must be `127.0.0.1:<port>` or `localhost:<port>` (DNS rebinding: a page of
///    another site resolved to 127.0.0.1 still sends its own host name);
/// 2. an `Origin`, when sent, must be this server's;
/// 3. `/api` calls: `Sec-Fetch-Site`, when sent, must be `same-origin` or `none` (other
///    sites, including other ports of 127.0.0.1, are `same-site`); every call but the launch
///    exchange needs the API key header; state-changing calls also need an `Origin`
///    (browsers always send it with `fetch`);
/// 4. other paths (the static frontend, which holds no secret) only take `GET` and `HEAD`;
///    a navigation from anywhere may load them, the page then talks to `/api` same-origin.
pub(crate) async fn guard(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    if !header(headers, &header::HOST).is_some_and(|h| state.hosts.iter().any(|a| a == h)) {
        return refuse(
            StatusCode::FORBIDDEN,
            ErrorKind::Forbidden,
            "unexpected Host header: open the manager at the URL `lw serve` printed",
        );
    }
    let origin = header(headers, &header::ORIGIN);
    if origin.is_some_and(|o| !state.origins.iter().any(|a| a == o)) {
        return refuse(
            StatusCode::FORBIDDEN,
            ErrorKind::Forbidden,
            "cross-origin request refused",
        );
    }
    let path = request.uri().path();
    let api = path == routes::API || path.starts_with("/api/");
    let safe = matches!(*request.method(), Method::GET | Method::HEAD);
    if api {
        if header(headers, &HeaderName::from_static("sec-fetch-site"))
            .is_some_and(|s| s != "same-origin" && s != "none")
        {
            return refuse(
                StatusCode::FORBIDDEN,
                ErrorKind::Forbidden,
                "cross-site request refused",
            );
        }
        if !safe && origin.is_none() {
            return refuse(
                StatusCode::FORBIDDEN,
                ErrorKind::Forbidden,
                "state-changing calls need an Origin header",
            );
        }
        if path != routes::EXCHANGE
            && !header(headers, &HeaderName::from_static(KEY_HEADER))
                .is_some_and(|k| state.keys.check(k))
        {
            return refuse(
                StatusCode::UNAUTHORIZED,
                ErrorKind::Unauthorized,
                "missing or wrong API key: open the launch URL `lw serve` printed",
            );
        }
    } else if !safe {
        return refuse(
            StatusCode::METHOD_NOT_ALLOWED,
            ErrorKind::BadRequest,
            "only GET is served outside /api",
        );
    }
    let mut response = next.run(request).await;
    let h = response.headers_mut();
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(
        HeaderName::from_static("cross-origin-opener-policy"),
        HeaderValue::from_static("same-origin"),
    );
    h.insert(
        HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("same-origin"),
    );
    if api {
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

/// Writes the launch page (mode 0600 on Unix, a new file with a random name).
pub(crate) fn write_launch_file(dir: &Path, url: &str) -> Result<PathBuf, ServeError> {
    let name = format!("lw-launch-{}.html", &random_hex()?[..16]);
    let path = dir.join(name);
    let err = |source| ServeError::LaunchFile {
        path: path.clone(),
        source,
    };
    std::fs::create_dir_all(dir).map_err(err)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path).map_err(err)?;
    let page = format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\">\
         <meta http-equiv=\"refresh\" content=\"0;url={url}\">\
         <title>leekwars-manager</title></head>\
         <body><a href=\"{url}\">Open the account manager</a></body></html>\n"
    );
    std::io::Write::write_all(&mut file, page.as_bytes()).map_err(err)?;
    Ok(path)
}

/// Removes the launch file, if any (best effort).
pub(crate) fn remove_launch_file(state: &AppState) {
    let path = state
        .launch_file
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    if let Some(path) = path {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ipv4_loopback() {
        assert!(check_address(&"127.0.0.1:0".parse().unwrap()).is_ok());
        for bad in [
            "0.0.0.0:80",
            "192.168.1.2:80",
            "127.0.0.2:80",
            "[::1]:80",
            "[::]:80",
        ] {
            assert!(check_address(&bad.parse().unwrap()).is_err(), "{bad}");
        }
    }

    #[test]
    fn launch_token_is_one_time() {
        let keys = Keys::new("t".repeat(64), "k".repeat(64));
        assert!(keys.exchange("wrong").is_none());
        assert_eq!(keys.exchange(&"t".repeat(64)), Some("k".repeat(64)));
        assert!(keys.exchange(&"t".repeat(64)).is_none());
        assert!(keys.check(&"k".repeat(64)));
        assert!(!keys.check("k"));
        assert!(!format!("{keys:?}").contains("kkk"));
    }

    #[test]
    fn keys_are_random() {
        let a = random_hex().unwrap();
        assert_eq!(a.len(), 64);
        assert_ne!(a, random_hex().unwrap());
    }

    #[test]
    fn launch_file_is_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_launch_file(dir.path(), "http://127.0.0.1:1/#launch=x").unwrap();
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .contains("#launch=x")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }
}
