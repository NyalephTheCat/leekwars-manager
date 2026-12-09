//! Data shared by the account manager's local server (`manager-server`) and its web frontend
//! (`manager-web`): the JSON values of every read, plans and their outcomes, request bodies,
//! errors and the API's routes.
//!
//! Plain `serde` types with no I/O, so the crate builds for the browser (WASM) as well as for
//! native front-ends. The shapes are those `manager-core` serialises (the server checks the
//! round trip): a value read from the core and sent as JSON deserialises into the type of the
//! same name here.
//!
//! Nothing here can hold a credential: API keys and session tokens stay in the core. The
//! only secret a front-end ever sends is a password, in [`api::LoginRequest`], to the local
//! server that forwards it to the site once.
//!
//! Unofficial: not affiliated with Leek Wars.

pub mod api;
pub mod daily;
pub mod model;
pub mod routes;
pub mod share;

pub use api::*;
pub use daily::*;
pub use model::*;
pub use share::*;
