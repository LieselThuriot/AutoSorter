//! AniDB flood protection.
//!
//! Spec: no more than one packet every 2 seconds; once more than a short burst has been sent,
//! no more than one packet every 4 seconds. The limiter is pure (time is passed in) so it can be
//! tested deterministically.

use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateLimitConfig {
    pub short_interval: Duration,
    pub long_interval: Duration,
    /// Packets sent at `short_interval` before switching to `long_interval`.
    pub burst: u32,
    /// Idle time after which the burst counter resets (otherwise 4s spacing persists).
    pub reset_after: Duration,
}

impl Default for RateLimitConfig {
    fn default() -> Self {
        Self {
            short_interval: Duration::from_secs(2),
            long_interval: Duration::from_secs(4),
            burst: 5,
            reset_after: Duration::from_secs(30 * 60),
        }
    }
}

#[derive(Debug, Clone)]
pub struct RateLimiter {
    cfg: RateLimitConfig,
    last_sent: Option<Instant>,
    /// Packets sent since the last idle reset.
    sent_in_run: u32,
}

impl RateLimiter {
    pub fn new(cfg: RateLimitConfig) -> Self {
        Self {
            cfg,
            last_sent: None,
            sent_in_run: 0,
        }
    }

    fn is_reset(&self, now: Instant) -> bool {
        self.last_sent
            .is_none_or(|last| now.saturating_duration_since(last) >= self.cfg.reset_after)
    }

    /// How long to wait before a packet may be sent at `now`.
    pub fn delay(&self, now: Instant) -> Duration {
        let Some(last) = self.last_sent else {
            return Duration::ZERO;
        };
        if self.is_reset(now) {
            return Duration::ZERO;
        }
        let interval = if self.sent_in_run >= self.cfg.burst {
            self.cfg.long_interval
        } else {
            self.cfg.short_interval
        };
        (last + interval).saturating_duration_since(now)
    }

    /// Must be called for every packet actually sent.
    pub fn record(&mut self, at: Instant) {
        if self.is_reset(at) {
            self.sent_in_run = 0;
        }
        self.sent_in_run = self.sent_in_run.saturating_add(1);
        self.last_sent = Some(at);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sends `n` packets as early as allowed; returns send offsets in whole seconds.
    fn simulate(limiter: &mut RateLimiter, start: Instant, from: Duration, n: usize) -> Vec<u64> {
        let mut now = start + from;
        let mut out = Vec::new();
        for _ in 0..n {
            now += limiter.delay(now);
            limiter.record(now);
            out.push((now - start).as_secs());
        }
        out
    }

    #[test]
    fn two_seconds_then_four_after_burst() {
        let t0 = Instant::now();
        let mut l = RateLimiter::new(RateLimitConfig::default());
        assert_eq!(l.delay(t0), Duration::ZERO);
        let sends = simulate(&mut l, t0, Duration::ZERO, 8);
        assert_eq!(sends, vec![0, 2, 4, 6, 8, 12, 16, 20]);
    }

    #[test]
    fn partial_wait_and_idle_reset() {
        let t0 = Instant::now();
        let mut l = RateLimiter::new(RateLimitConfig::default());
        l.record(t0);
        assert_eq!(
            l.delay(t0 + Duration::from_millis(500)),
            Duration::from_millis(1500)
        );
        assert_eq!(l.delay(t0 + Duration::from_secs(3)), Duration::ZERO);
        let sends = simulate(&mut l, t0, Duration::ZERO, 6);
        assert_eq!(sends, vec![2, 4, 6, 8, 12, 16]);
        // A shorter idle period keeps the long-term 4s spacing.
        let sends = simulate(&mut l, t0, Duration::from_secs(100), 2);
        assert_eq!(sends, vec![100, 104]);
        // Only 30 minutes of idle restores the burst allowance.
        let sends = simulate(&mut l, t0, Duration::from_secs(104 + 1800), 6);
        assert_eq!(sends, vec![1904, 1906, 1908, 1910, 1912, 1916]);
    }
}
