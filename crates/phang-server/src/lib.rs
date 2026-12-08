//! ผังไลฟ์ HTTP engine: a drop-in replacement for the Go `phanglive-backend` (backend/*.go).
//!
//! The request path is [`app::handle`]: Host guard → Go 1.22 `ServeMux` rules ([`router`]) →
//! handler. JSON is written with Go's `encoding/json` rules ([`gojson`]); files are served the way
//! `http.ServeFile` serves them ([`servefile`]). ffmpeg/ffprobe and the stream supervisor sit
//! are [`phang_media::Media`] (`App::media`), with the callbacks in [`media`].

pub mod api;
pub mod app;
pub mod goclient;
pub mod gojson;
pub mod gopath;
pub mod hub;
pub mod live;
pub mod media;
pub mod model;
pub mod resp;
pub mod rooms;
pub mod router;
pub mod servefile;
pub mod server;
pub mod text;
pub mod zip;
