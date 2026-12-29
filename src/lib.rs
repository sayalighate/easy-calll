pub mod api;
pub mod ice;
pub mod ratelimit;
pub mod room;
pub mod signal;
pub mod state;
pub mod web;

use axum::Router;
use state::SharedState;

/// The full HTTP application.
pub fn app(state: SharedState) -> Router {
    Router::new()
        .merge(api::router())
        .merge(ice::router())
        .merge(signal::router())
        .merge(web::router())
        .layer(axum::middleware::map_response(web::security_headers))
        .with_state(state)
}
