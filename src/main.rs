use easy_call::state::{system_clock, AppState, Config};
use std::net::SocketAddr;
use std::time::Duration;

fn env_or<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[tokio::main]
async fn main() {
    let bind: SocketAddr = env_or("BIND", "0.0.0.0:8080".parse().unwrap());
    let defaults = Config::default();
    let config = Config {
        trust_proxy: env_or("TRUST_PROXY", false),
        create_limit: env_or("CREATE_LIMIT", defaults.create_limit),
        create_window_secs: env_or("CREATE_WINDOW_SECS", defaults.create_window_secs),
        max_rooms: env_or("MAX_ROOMS", defaults.max_rooms),
    };
    let state = AppState::new(config, system_clock());

    // Drop expired rooms once a minute.
    let sweeper = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        loop {
            tick.tick().await;
            let now = sweeper.now();
            sweeper.rooms.lock().unwrap().purge_expired(now);
        }
    });

    let app = easy_call::api::router().with_state(state);
    let listener = tokio::net::TcpListener::bind(bind)
        .await
        .expect("bind failed");
    eprintln!("easy-call listening on {bind}");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await
    .expect("server error");
}
