//! Keeps the computer from going to sleep on its own (Electron `powerSaveBlocker`
//! 'prevent-app-suspension'), and the screen on too when asked: closing a laptop's lid or
//! choosing Sleep still works.

use std::sync::mpsc::{Sender, channel};

use crate::native::{begin_awake, end_awake};

/// How awake the computer is asked to stay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Keep {
    /// It may sleep.
    #[default]
    Off,
    /// No sleep; the screen may still turn off.
    Computer,
    /// No sleep and the screen stays on: macOS stops drawing a hidden window's live video while
    /// the screen is off.
    Screen,
}

/// One thread of its own holds the request: on Windows it belongs to the thread that made it.
/// The system drops it when the app ends, however it ends.
pub struct Awake {
    to: Sender<Keep>,
    now: Keep,
}

impl Awake {
    pub fn new() -> std::io::Result<Self> {
        let (to, from) = channel::<Keep>();
        std::thread::Builder::new()
            .name("awake".into())
            .spawn(move || {
                let mut held = None;
                while let Ok(keep) = from.recv() {
                    // A different request: the old one ends first.
                    if let Some(h) = held.take() {
                        end_awake(h);
                    }
                    if keep != Keep::Off {
                        held = begin_awake(keep == Keep::Screen);
                        if held.is_none() {
                            phang_log::log!("awake: the system refused to stay awake");
                        }
                    }
                }
                if let Some(h) = held.take() {
                    end_awake(h);
                }
            })?;
        Ok(Self { to, now: Keep::Off })
    }

    /// Asks the system to stay awake (and the screen on), or lets it sleep again. True when this
    /// changed anything.
    pub fn set(&mut self, keep: Keep) -> bool {
        if self.now == keep || self.to.send(keep).is_err() {
            return false;
        }
        self.now = keep;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changes_count() {
        let mut a = Awake::new().unwrap();
        assert!(!a.set(Keep::Off));
        assert!(a.set(Keep::Computer));
        assert!(!a.set(Keep::Computer));
        assert!(a.set(Keep::Screen));
        assert!(a.set(Keep::Computer));
        assert!(a.set(Keep::Off));
    }
}
