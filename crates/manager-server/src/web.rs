//! The built frontend: files of the dist directory, `index.html` for the app's routes, and a
//! page explaining how to build it when it is missing.

use std::path::{Component, Path, PathBuf};

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::http::header::{self, HeaderValue};
use axum::response::{Html, IntoResponse, Response};

use crate::AppState;
use crate::error::Failure;

/// Where the frontend is.
#[derive(Clone, Debug)]
pub(crate) struct Web {
    dir: Option<PathBuf>,
}

/// Shown when the frontend is not built.
const NOT_BUILT: &str = r#"<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><title>leekwars-manager</title></head>
<body>
<h1>leekwars-manager</h1>
<p>The server and its API run, but the web frontend is not built.</p>
<p>Build it with <code>just web</code> in the leekwars-manager checkout (or pass
<code>--web-dir</code> to <code>lw serve</code>), then restart <code>lw serve</code>.</p>
</body></html>
"#;

impl Web {
    pub(crate) fn new(dir: Option<PathBuf>) -> Self {
        Web {
            dir: dir.filter(|d| d.join("index.html").is_file()),
        }
    }

    pub(crate) fn is_built(&self) -> bool {
        self.dir.is_some()
    }

    /// The file for a request path: a file of the dist directory, or `index.html` for an
    /// app route (no extension). `None` for anything else, including any path that would
    /// leave the directory.
    fn resolve(&self, path: &str) -> Option<PathBuf> {
        let dir = self.dir.as_ref()?;
        let rel = path.trim_start_matches('/');
        let mut file = dir.clone();
        for part in Path::new(rel).components() {
            match part {
                Component::Normal(p) if !p.to_string_lossy().starts_with('.') => file.push(p),
                _ => return None,
            }
        }
        if rel.is_empty() {
            return Some(dir.join("index.html"));
        }
        if file.is_file() {
            return Some(file);
        }
        let last = rel.rsplit('/').next().unwrap_or("");
        (!last.contains('.')).then(|| dir.join("index.html"))
    }
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("json") => "application/json",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Serves the frontend (every path the API does not route).
pub(crate) async fn serve(State(state): State<AppState>, request: Request) -> Response {
    let path = request.uri().path().to_owned();
    if path == "/api" || path.starts_with("/api/") {
        return Failure::not_found(format!("no API route {path}")).into_response();
    }
    if !state.web.is_built() {
        return Html(NOT_BUILT).into_response();
    }
    let Some(file) = state.web.resolve(&path) else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    match tokio::fs::read(&file).await {
        Ok(bytes) => {
            let mut response = bytes.into_response();
            response.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static(content_type(&file)),
            );
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
            response
        }
        Err(_) => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_inside_the_directory_only() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("index.html"), "<html>").unwrap();
        std::fs::write(dir.path().join("app.js"), "x").unwrap();
        let web = Web::new(Some(dir.path().to_owned()));
        let index = dir.path().join("index.html");
        assert_eq!(web.resolve("/"), Some(index.clone()));
        assert_eq!(web.resolve("/app.js"), Some(dir.path().join("app.js")));
        assert_eq!(web.resolve("/plans"), Some(index.clone()));
        assert_eq!(web.resolve("/leeks/main/12"), Some(index));
        assert_eq!(web.resolve("/missing.js"), None);
        assert_eq!(web.resolve("/../secret"), None);
        assert_eq!(web.resolve("/a/../../secret"), None);
        assert_eq!(web.resolve("/.env"), None);
        assert!(!Web::new(Some(dir.path().join("nope"))).is_built());
    }
}
