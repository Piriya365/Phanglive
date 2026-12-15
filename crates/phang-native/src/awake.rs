//! Keeps the computer from going to sleep on its own (Electron `powerSaveBlocker`
//! 'prevent-app-suspension'): the screen may still turn off, and closing a laptop's lid or
//! choosing Sleep still works.

use std::sync::mpsc::{Sender, channel};

use crate::native::{begin_awake, end_awake};

/// One thread of its own holds the request: on Windows it belongs to the thread that made it.
/// The system drops it when the app ends, however it ends.
pub struct Awake {
    to: Sender<bool>,
    on: bool,
}

impl Awake {
    pub fn new() -> std::io::Result<Self> {
        let (to, from) = channel::<bool>();
        std::thread::Builder::new()
            .name("awake".into())
            .spawn(move || {
                let mut held = None;
                while let Ok(on) = from.recv() {
                    if on && held.is_none() {
                        held = begin_awake();
                        if held.is_none() {
                            eprintln!("awake: the system refused to stay awake");
                        }
                    } else if !on && let Some(h) = held.take() {
                        end_awake(h);
                    }
                }
                if let Some(h) = held.take() {
                    end_awake(h);
                }
            })?;
        Ok(Self { to, on: false })
    }

    /// Asks the system to stay awake, or lets it sleep again. True when this changed anything.
    pub fn set(&mut self, on: bool) -> bool {
        if self.on == on || self.to.send(on).is_err() {
            return false;
        }
        self.on = on;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changes_count() {
        let mut a = Awake::new().unwrap();
        assert!(!a.set(false));
        assert!(a.set(true));
        assert!(!a.set(true));
        assert!(a.set(false));
    }
}
