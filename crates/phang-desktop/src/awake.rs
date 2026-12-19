//! No sleep while a live is on (electron/main.js `startPowerGuard`): a live sent from this app,
//! or a channel added by @handle that is on air now. Waiting for a channel to go live does not
//! count, or a computer left with the app open would never sleep. While such a live is on and
//! its channel has the face check on, the screen stays on too: with the screen off macOS stops
//! drawing the hidden live window's video, and nobody can be seen. A screen that is already off
//! then is turned on.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::app::{Shell, lock};
use crate::onair::{OnAir, watches_channel};
use phang_native::Keep;

const EVERY: Duration = Duration::from_secs(15);

pub async fn run_loop(shell: Arc<Shell>) {
    let mut awake = match phang_native::Awake::new() {
        Ok(a) => a,
        Err(e) => return phang_log::log!("awake: {e}"),
    };
    let mut every = tokio::time::interval(EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        if shell.quitting.load(Ordering::SeqCst) {
            return;
        }
        // No answer: leave things as they are.
        let Ok(lives) = shell.api.get("/api/live").await else {
            continue;
        };
        let hubs: Vec<(String, String)> = lock(&shell.hubs)
            .iter()
            .map(|(s, e)| (s.clone(), e.handle.clone()))
            .collect();
        let watched: Vec<(String, bool)> = hubs
            .into_iter()
            .map(|(s, h)| (s, shell.hosts.on_for(&h)))
            .collect();
        let keep = keep(&lives, &watched, &lock(&shell.onair), Instant::now());
        // Keeping the screen on does not turn it on when it went off before the live began.
        if keep == Keep::Screen && phang_native::wake_screen() {
            phang_log::log!(
                "awake: the screen was off during a live with the face check, turned it on"
            );
        }
        if awake.set(keep) {
            phang_log::log!(
                "awake: {}",
                match keep {
                    Keep::Off => "off",
                    Keep::Computer => "live on, no sleep",
                    Keep::Screen => "live on with the face check, screen stays on",
                }
            );
        }
    }
}

/// `lives` is `GET /api/live`; `watched` the session ids with a hub window open, each with
/// whether its channel has the face check on.
fn keep(lives: &Value, watched: &[(String, bool)], onair: &OnAir, now: Instant) -> Keep {
    let own = lives
        .get("items")
        .and_then(Value::as_array)
        .is_some_and(|l| !l.is_empty());
    // A hub of an own live counts while an own live is on; a channel's, while it is on air.
    let live = |s: &str| {
        if watches_channel(s) {
            onair.on_air(s, now)
        } else {
            own
        }
    };
    if watched.iter().any(|(s, faces)| *faces && live(s)) {
        Keep::Screen
    } else if own || watched.iter().any(|(s, _)| watches_channel(s) && live(s)) {
        Keep::Computer
    } else {
        Keep::Off
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn awake_only_while_live() {
        let now = Instant::now();
        let none = json!({"items": []});
        let own = json!({"items": [{}]});
        let w = |faces| vec![("x-1".to_string(), faces)];
        let mut air = OnAir::default();
        assert_eq!(
            keep(&none, &w(true), &air, now),
            Keep::Off,
            "waiting for a live"
        );
        assert_eq!(keep(&own, &[], &air, now), Keep::Computer, "own live");
        air.frame("x-1", &[], false, now, chrono::Utc::now());
        assert_eq!(
            keep(&none, &w(false), &air, now),
            Keep::Computer,
            "channel on air"
        );
        assert_eq!(
            keep(&none, &w(true), &air, now),
            Keep::Screen,
            "face check on"
        );
        assert_eq!(keep(&none, &[], &air, now), Keep::Off, "no longer watched");
        let later = now + crate::onair::QUIET + Duration::from_secs(1);
        assert_eq!(
            keep(&none, &w(true), &air, later),
            Keep::Off,
            "live is over"
        );
        // An own live that has ended may leave its hub window for a moment.
        let ended = [("s1".to_string(), true)];
        assert_eq!(keep(&none, &ended, &air, now), Keep::Off);
        assert_eq!(
            keep(&own, &ended, &air, now),
            Keep::Screen,
            "own live, face check on"
        );
    }
}
