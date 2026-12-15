//! No sleep while a live is on (electron/main.js `startPowerGuard`): a live sent from this app,
//! or a channel added by @handle that is on air now. Waiting for a channel to go live does not
//! count, or a computer left with the app open would never sleep.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::app::{Shell, lock};
use crate::onair::{OnAir, watches_channel};

const EVERY: Duration = Duration::from_secs(15);

pub async fn run_loop(shell: Arc<Shell>) {
    let mut awake = match phang_native::Awake::new() {
        Ok(a) => a,
        Err(e) => return eprintln!("awake: {e}"),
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
        let watched: Vec<String> = lock(&shell.hubs).keys().cloned().collect();
        let on = live_now(&lives, &watched, &lock(&shell.onair), Instant::now());
        if awake.set(on) {
            eprintln!("awake: {}", if on { "live on, no sleep" } else { "off" });
        }
    }
}

/// `lives` is `GET /api/live`; `watched` the session ids with a hub window open.
fn live_now(lives: &Value, watched: &[String], onair: &OnAir, now: Instant) -> bool {
    lives
        .get("items")
        .and_then(Value::as_array)
        .is_some_and(|l| !l.is_empty())
        || watched
            .iter()
            .any(|s| watches_channel(s) && onair.on_air(s, now))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn awake_only_while_live() {
        let now = Instant::now();
        let none = json!({"items": []});
        let watched = ["x-1".to_string()];
        let mut air = OnAir::default();
        assert!(!live_now(&none, &watched, &air, now), "waiting for a live");
        assert!(
            live_now(&json!({"items": [{}]}), &[], &air, now),
            "own live"
        );
        air.frame("x-1", &[], false, now, chrono::Utc::now());
        assert!(live_now(&none, &watched, &air, now), "channel on air");
        assert!(!live_now(&none, &[], &air, now), "no longer watched");
        let later = now + crate::onair::QUIET + Duration::from_secs(1);
        assert!(!live_now(&none, &watched, &air, later), "live is over");
        // An own live that has ended may leave its hub window for a moment.
        assert!(!live_now(&none, &["s1".to_string()], &air, now));
    }
}
