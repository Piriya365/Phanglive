//! ผังไลฟ์ desktop shell, phase 2a: the Tauri app that replaces Electron for the comment
//! feature. See the crate README.
//!
//! - [`app`]: start-up (engine in-process on 127.0.0.1, main window with `window.phang`), exit.
//! - [`hub`]: the shared reply account's hidden windows (read chat, type replies).
//! - [`capture`]: a JPEG of each live's hub page every 30 s.
//! - [`hosts`]: which enrolled hosts are in those, and for how long (off unless switched on).
//! - [`awake`]: no sleep while a live is on.
//! - [`comments`]: a live's comments as a CSV file (with times).
//! - [`ingest`]: the one command TikTok pages may call (chat frames, size/rate limited).
//! - [`monitor`]: the live monitor panel docked on the right of the main window (one channel or
//!   the wall).
//! - [`login`]: TikTok login/logout per account (per-account browser profile).
//! - typing itself is `phang_native::type_comment`.

pub mod app;
pub mod avatars;
pub mod awake;
pub mod capture;
pub mod cloud;
pub mod commands;
pub mod comments;
pub mod engine;
pub mod hosts;
pub mod hub;
pub mod ids;
pub mod ingest;
pub mod login;
pub mod monitor;
pub mod onair;
pub mod paths;
pub mod recap;
pub mod sales;
pub mod scripts;
pub mod selftest;
pub mod team;
pub mod update;

pub use app::run;
