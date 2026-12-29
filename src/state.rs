//! Shared application state.

use crate::ratelimit::RateLimiter;
use crate::room::RoomStore;
use crate::signal::Hub;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

/// Source of the current time in unix seconds. Injected so tests can control it.
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

pub fn system_clock() -> Clock {
    Arc::new(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    })
}

#[derive(Clone, Debug)]
pub struct Config {
    /// Use the left-most `X-Forwarded-For` address as the client address.
    /// Enable only behind a reverse proxy that sets this header.
    pub trust_proxy: bool,
    /// Rooms one client may create per window.
    pub create_limit: u32,
    pub create_window_secs: u64,
    pub max_rooms: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            trust_proxy: false,
            create_limit: 20,
            create_window_secs: 10 * 60,
            max_rooms: crate::room::DEFAULT_MAX_ROOMS,
        }
    }
}

pub struct AppState {
    pub rooms: Mutex<RoomStore>,
    pub create_limiter: Mutex<RateLimiter>,
    pub hub: Mutex<Hub>,
    pub clock: Clock,
    pub config: Config,
}

pub type SharedState = Arc<AppState>;

impl AppState {
    pub fn new(config: Config, clock: Clock) -> SharedState {
        Arc::new(Self {
            rooms: Mutex::new(RoomStore::with_limit(config.max_rooms)),
            create_limiter: Mutex::new(RateLimiter::new(
                config.create_limit,
                config.create_window_secs,
            )),
            hub: Mutex::new(Hub::new()),
            clock,
            config,
        })
    }

    pub fn now(&self) -> u64 {
        (self.clock)()
    }
}
