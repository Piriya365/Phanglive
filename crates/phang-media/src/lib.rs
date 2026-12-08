//! ผังไลฟ์ M4: media tools and the live ffmpeg supervisor (port of `backend/media.go` and
//! `backend/stream.go`, plus the clip preparation in `features.go`).
//!
//! The server keeps one [`Media`] and calls its async methods; see README.md for the Go → Rust
//! map and what changed on purpose.

pub mod api;
pub mod args;
pub mod consts;
mod engine;
pub mod filename;
mod live;
pub mod probe;
pub mod proc;
pub mod progress;
pub mod store;
pub mod text;
pub mod tools;

pub use api::{
    ApiError, LiveEvent, LiveHooks, LiveStatus, MediaError, NoHooks, NotLive, StartError, Started,
};
pub use consts::Tunables;
pub use engine::{Media, PREPARE_INTERRUPTED, probe_with};
pub use filename::{normalize_video_filename, safe_name};
pub use probe::Probe;
