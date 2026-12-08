//! Core of the ผังไลฟ์ engine, ported from `backend/db.go` and the non-handler parts of
//! `backend/main.go`.
//!
//! - [`db`]: open `phanglive.db` exactly like Go (`openDB`), schema + startup migrations,
//!   settings and audit storage helpers.
//! - [`ids`]: `newID` / `nowISO` with byte-identical output.
//! - [`guard`]: the Host-header check Go wraps around every request (`guard`).
//! - [`cli`]: the `-data` / `-web` / `-port` flags and the `LISTEN <port>` stdout line.
//! - [`text`]: small string helpers the stored data depends on (`truncate`).
//!
//! Nothing here changes the database schema: Go must still be able to open a database Rust
//! has opened (rollback).

pub mod cli;
pub mod db;
pub mod guard;
pub mod ids;
pub mod text;

pub use db::{AuditEntry, Db};
pub use ids::{new_id, now_iso};
