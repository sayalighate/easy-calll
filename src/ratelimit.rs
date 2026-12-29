//! Fixed-window rate limiter keyed by client address.

use std::collections::HashMap;

/// Entries beyond this count trigger a sweep of stale windows.
const SWEEP_THRESHOLD: usize = 10_000;

pub struct RateLimiter {
    max: u32,
    window_secs: u64,
    hits: HashMap<String, (u64, u32)>,
}

impl RateLimiter {
    pub fn new(max: u32, window_secs: u64) -> Self {
        Self {
            max,
            window_secs,
            hits: HashMap::new(),
        }
    }

    /// Record a hit for `key`. Returns `false` if the key is over its limit.
    pub fn check(&mut self, key: &str, now: u64) -> bool {
        if self.hits.len() >= SWEEP_THRESHOLD {
            let w = self.window_secs;
            self.hits.retain(|_, (start, _)| now < *start + w);
        }
        let entry = self.hits.entry(key.to_string()).or_insert((now, 0));
        if now >= entry.0 + self.window_secs {
            *entry = (now, 0);
        }
        if entry.1 >= self.max {
            return false;
        }
        entry.1 += 1;
        true
    }

    pub fn tracked(&self) -> usize {
        self.hits.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_up_to_max_then_blocks() {
        let mut l = RateLimiter::new(3, 60);
        assert!(l.check("a", 0));
        assert!(l.check("a", 1));
        assert!(l.check("a", 2));
        assert!(!l.check("a", 3));
    }

    #[test]
    fn keys_are_independent() {
        let mut l = RateLimiter::new(1, 60);
        assert!(l.check("a", 0));
        assert!(l.check("b", 0));
        assert!(!l.check("a", 0));
    }

    #[test]
    fn window_resets() {
        let mut l = RateLimiter::new(1, 60);
        assert!(l.check("a", 0));
        assert!(!l.check("a", 59));
        assert!(l.check("a", 60));
    }

    #[test]
    fn stale_entries_are_swept() {
        let mut l = RateLimiter::new(1, 10);
        for i in 0..SWEEP_THRESHOLD {
            l.check(&i.to_string(), 0);
        }
        assert_eq!(l.tracked(), SWEEP_THRESHOLD);
        l.check("new", 100);
        assert_eq!(l.tracked(), 1);
    }
}
