//! Pure pause and teardown rules for video wallpapers. No OS calls.

use std::collections::BTreeSet;

use crate::config::Performance;

/// Why a monitor's video is currently paused or torn down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseReason {
    Manual,
    Locked,
    Battery,
    Idle,
    Covered,
}

impl PauseReason {
    /// Plain-language status label for the UI.
    pub fn label(self) -> &'static str {
        match self {
            PauseReason::Manual => "Paused manually",
            PauseReason::Locked => "Paused: screen locked",
            PauseReason::Battery => "Paused: on battery",
            PauseReason::Idle => "Paused: idle",
            PauseReason::Covered => "Paused: covered",
        }
    }
}

/// System signals observed by the daemon.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Signals {
    pub manual_pause: bool,
    pub locked: bool,
    pub on_battery: bool,
    pub idle: bool,
    /// Monitor IDs currently covered by a fullscreen or maximised window.
    pub covered: BTreeSet<String>,
}

/// Desired playback state for one video monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackState {
    Playing,
    Paused(PauseReason),
    TornDown(PauseReason),
}

/// Decides whether `monitor_id` should be playing, paused, or torn down at `now_secs`.
/// Returns `(next_state, next_paused_since)`.
pub fn evaluate(
    perf: &Performance,
    signals: &Signals,
    monitor_id: &str,
    paused_since: Option<u64>,
    now_secs: u64,
) -> (PlaybackState, Option<u64>) {
    let reason = pause_reason(perf, signals, monitor_id);
    match reason {
        None => (PlaybackState::Playing, None),
        Some(reason) => {
            let since = paused_since.unwrap_or(now_secs);
            if perf.teardown_grace_secs > 0
                && now_secs.saturating_sub(since) >= u64::from(perf.teardown_grace_secs)
            {
                (PlaybackState::TornDown(reason), Some(since))
            } else {
                (PlaybackState::Paused(reason), Some(since))
            }
        }
    }
}

/// Seconds until a currently paused monitor should be torn down, or `None` if no
/// teardown is pending.
pub fn remaining_grace_secs(
    perf: &Performance,
    state: PlaybackState,
    paused_since: Option<u64>,
    now_secs: u64,
) -> Option<u64> {
    if perf.teardown_grace_secs == 0 {
        return None;
    }
    match (state, paused_since) {
        (PlaybackState::Paused(_), Some(since)) => {
            let elapsed = now_secs.saturating_sub(since);
            Some(u64::from(perf.teardown_grace_secs).saturating_sub(elapsed))
        }
        _ => None,
    }
}

fn pause_reason(perf: &Performance, signals: &Signals, monitor_id: &str) -> Option<PauseReason> {
    if signals.manual_pause {
        Some(PauseReason::Manual)
    } else if perf.pause_on_lock && signals.locked {
        Some(PauseReason::Locked)
    } else if perf.pause_on_battery && signals.on_battery {
        Some(PauseReason::Battery)
    } else if perf.idle_pause_minutes > 0 && signals.idle {
        Some(PauseReason::Idle)
    } else if perf.pause_when_covered && signals.covered.contains(monitor_id) {
        Some(PauseReason::Covered)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plays_when_no_signal_triggers() {
        let perf = Performance::default();
        let signals = Signals::default();
        assert_eq!(
            evaluate(&perf, &signals, "m1", None, 100),
            (PlaybackState::Playing, None)
        );
    }

    #[test]
    fn pauses_only_the_covered_monitor_and_tears_down_after_grace() {
        let perf = Performance::default();
        let mut signals = Signals::default();
        signals.covered.insert("m1".into());

        let (state, since) = evaluate(&perf, &signals, "m1", None, 100);
        assert_eq!(state, PlaybackState::Paused(PauseReason::Covered));
        assert_eq!(since, Some(100));
        assert_eq!(remaining_grace_secs(&perf, state, since, 110), Some(20));

        // Uncovered monitor keeps playing.
        assert_eq!(
            evaluate(&perf, &signals, "m2", None, 110),
            (PlaybackState::Playing, None)
        );

        // At 30 seconds, m1 tears down.
        let (state, since) = evaluate(&perf, &signals, "m1", since, 130);
        assert_eq!(state, PlaybackState::TornDown(PauseReason::Covered));
        assert_eq!(since, Some(100));
        assert_eq!(remaining_grace_secs(&perf, state, since, 130), None);
    }

    #[test]
    fn respects_disabled_rules_and_zero_grace() {
        let perf = Performance {
            pause_when_covered: false,
            pause_on_lock: false,
            pause_on_battery: false,
            idle_pause_minutes: 0,
            teardown_grace_secs: 0,
            ..Performance::default()
        };
        let mut signals = Signals {
            manual_pause: false,
            locked: true,
            on_battery: true,
            idle: true,
            covered: BTreeSet::from(["m1".into()]),
        };
        assert_eq!(
            evaluate(&perf, &signals, "m1", None, 10),
            (PlaybackState::Playing, None)
        );
        signals.manual_pause = true;
        let (state, since) = evaluate(&perf, &signals, "m1", None, 10);
        assert_eq!(state, PlaybackState::Paused(PauseReason::Manual));
        // With teardown_grace_secs == 0, it never tears down.
        assert_eq!(
            evaluate(&perf, &signals, "m1", since, 10_000),
            (PlaybackState::Paused(PauseReason::Manual), Some(10))
        );
        assert_eq!(remaining_grace_secs(&perf, state, since, 10), None);
    }

    #[test]
    fn priority_orders_manual_lock_battery_idle_covered() {
        let perf = Performance::default();
        let mut signals = Signals {
            manual_pause: true,
            locked: true,
            on_battery: true,
            idle: true,
            covered: BTreeSet::from(["m1".into()]),
        };
        assert_eq!(
            evaluate(&perf, &signals, "m1", None, 0).0,
            PlaybackState::Paused(PauseReason::Manual)
        );
        signals.manual_pause = false;
        assert_eq!(
            evaluate(&perf, &signals, "m1", None, 0).0,
            PlaybackState::Paused(PauseReason::Locked)
        );
        signals.locked = false;
        assert_eq!(
            evaluate(&perf, &signals, "m1", None, 0).0,
            PlaybackState::Paused(PauseReason::Battery)
        );
        signals.on_battery = false;
        assert_eq!(
            evaluate(&perf, &signals, "m1", None, 0).0,
            PlaybackState::Paused(PauseReason::Idle)
        );
        signals.idle = false;
        assert_eq!(
            evaluate(&perf, &signals, "m1", None, 0).0,
            PlaybackState::Paused(PauseReason::Covered)
        );
    }
}
