pub mod api;
pub mod ratelimit;
pub mod room;
pub mod signal;
pub mod state;

use axum::Router;
use state::SharedState;

/// The full HTTP application.
pub fn app(state: SharedState) -> Router {
    Router::new()
        .merge(api::router())
        .merge(signal::router())
        .with_state(state)
}
