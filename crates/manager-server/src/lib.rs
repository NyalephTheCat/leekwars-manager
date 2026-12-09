//! Local web server of the Leek Wars account manager (unofficial).
//!
//! A JSON API over [`manager_core::Manager`] and the built web frontend (`manager-web`), for
//! one user on one machine:
//!
//! - listens on **127.0.0.1 only** ([`check_address`] refuses anything else);
//! - every `/api` call carries the per-process **API key** (header [`KEY_HEADER`]), random
//!   at each start and never printed: the browser gets it once, by exchanging the one-time
//!   **launch token** of the launch URL (`http://127.0.0.1:<port>/#launch=<token>`; a
//!   fragment, so it is never sent in a request line or logged);
//! - **`Host` and `Origin` checks** on every request (DNS rebinding, cross-origin pages,
//!   other local sites: `Sec-Fetch-Site` must be `same-origin`), no CORS, state-changing
//!   calls need an `Origin`, a JSON body and the key header (CSRF);
//! - strict security headers (CSP without inline scripts, no framing, no referrer);
//! - credentials never leave the core: plans, reports and errors carry no token; a session
//!   login posts the password to this server only, which hands it to the core once.
//!
//! Every account write is still plan → confirm in the core (`POST /api/plans`, then
//! `POST /api/plans/{id}/confirm`), and read-only mode is the core's. The threat model is in
//! the book's "Web app" page.
//!
//! Unofficial: not affiliated with Leek Wars.

mod api;
mod daily;
mod error;
mod security;
mod share;
mod web;

use std::future::Future;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::Router;
use manager_core::Manager;
use tokio::net::TcpListener;

pub use manager_protocol::KEY_HEADER;
pub use security::check_address;

/// Port `lw serve` listens on by default.
pub const DEFAULT_PORT: u16 = 7317;

/// Where and what to serve.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServeOptions {
    /// Address to listen on: `127.0.0.1` and a port (0: any free port).
    pub addr: SocketAddr,
    /// Directory of the built frontend (`index.html`, the WASM bundle, styles). Without it
    /// the server answers a page saying how to build it; the API works either way.
    pub web_dir: Option<PathBuf>,
}

impl Default for ServeOptions {
    fn default() -> Self {
        ServeOptions {
            addr: SocketAddr::from((Ipv4Addr::LOCALHOST, DEFAULT_PORT)),
            web_dir: default_web_dir(),
        }
    }
}

/// The frontend built in this checkout (`crates/manager-web/dist`, see `just web`), if it
/// exists.
pub fn default_web_dir() -> Option<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../manager-web/dist");
    dir.join("index.html").is_file().then_some(dir)
}

/// Why the server could not start.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ServeError {
    /// The address is not 127.0.0.1.
    #[error(
        "refusing to listen on {0}: the manager's server listens on 127.0.0.1 only (other machines and other interfaces must not reach it)"
    )]
    NotLoopback(SocketAddr),
    /// The port could not be bound.
    #[error("cannot listen on {addr}: {source}")]
    Bind {
        /// The address.
        addr: SocketAddr,
        /// Cause.
        source: std::io::Error,
    },
    /// The system gave no randomness for the keys.
    #[error("no randomness for the server's keys: {0}")]
    Random(String),
    /// The launch file could not be written.
    #[error("launch file {path}: {source}")]
    LaunchFile {
        /// Its path.
        path: PathBuf,
        /// Cause.
        source: std::io::Error,
    },
}

/// Shared by the handlers.
#[derive(Debug)]
pub(crate) struct Inner {
    pub manager: Arc<Manager>,
    pub keys: security::Keys,
    /// Accepted `Host` values.
    pub hosts: Vec<String>,
    /// Accepted `Origin` values.
    pub origins: Vec<String>,
    pub web: web::Web,
    /// The launch file, removed once the launch token is used.
    pub launch_file: Mutex<Option<PathBuf>>,
}

pub(crate) type AppState = Arc<Inner>;

/// A bound server, not yet running.
#[derive(Debug)]
pub struct Server {
    listener: TcpListener,
    state: AppState,
    addr: SocketAddr,
    launch_token: String,
}

impl Server {
    /// Checks the address (127.0.0.1 only), binds it and draws the keys.
    pub async fn bind(manager: Arc<Manager>, options: ServeOptions) -> Result<Server, ServeError> {
        check_address(&options.addr)?;
        let listener =
            TcpListener::bind(options.addr)
                .await
                .map_err(|source| ServeError::Bind {
                    addr: options.addr,
                    source,
                })?;
        let addr = listener.local_addr().map_err(|source| ServeError::Bind {
            addr: options.addr,
            source,
        })?;
        let launch_token = security::random_hex()?;
        let keys = security::Keys::new(launch_token.clone(), security::random_hex()?);
        let port = addr.port();
        let hosts = vec![format!("127.0.0.1:{port}"), format!("localhost:{port}")];
        let origins = hosts.iter().map(|h| format!("http://{h}")).collect();
        let state = Arc::new(Inner {
            manager,
            keys,
            hosts,
            origins,
            web: web::Web::new(options.web_dir),
            launch_file: Mutex::new(None),
        });
        Ok(Server {
            listener,
            state,
            addr,
            launch_token,
        })
    }

    /// The address it listens on.
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// The page's address, without the launch token.
    pub fn base_url(&self) -> String {
        format!("http://{}/", self.addr)
    }

    /// The launch URL: the page, with the one-time launch token in the fragment. Whoever
    /// opens it first gets the API key; print it to the user's terminal only.
    pub fn launch_url(&self) -> String {
        format!(
            "{}#{}={}",
            self.base_url(),
            manager_protocol::LAUNCH_FRAGMENT,
            self.launch_token
        )
    }

    /// Whether the frontend is built and served.
    pub fn serves_frontend(&self) -> bool {
        self.state.web.is_built()
    }

    /// Writes a launch file in `dir`: a page readable by the user only (mode 0600 on Unix)
    /// that redirects to the launch URL, so a browser can be opened on it without putting
    /// the token on a command line other users can read. It is removed once the token is
    /// used, and when the server stops.
    pub fn write_launch_file(&self, dir: &Path) -> Result<PathBuf, ServeError> {
        let path = security::write_launch_file(dir, &self.launch_url())?;
        *self
            .state
            .launch_file
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(path.clone());
        Ok(path)
    }

    /// The router (tests drive it without a socket).
    pub fn router(&self) -> Router {
        router(Arc::clone(&self.state))
    }

    /// Serves until `shutdown` completes, then removes the launch file if still there.
    pub async fn run<F>(self, shutdown: F) -> std::io::Result<()>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let app = router(Arc::clone(&self.state));
        let result = axum::serve(self.listener, app)
            .with_graceful_shutdown(shutdown)
            .await;
        security::remove_launch_file(&self.state);
        result
    }
}

fn router(state: AppState) -> Router {
    api::routes()
        .fallback(web::serve)
        .layer(axum::middleware::from_fn_with_state(
            Arc::clone(&state),
            security::guard,
        ))
        .with_state(state)
}
