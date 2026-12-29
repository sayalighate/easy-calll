use easy_call::ice::{split_list, IceConfig};
use easy_call::state::{system_clock, AppState, Config};
use std::net::SocketAddr;
use std::time::Duration;

fn env_or<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn env_str(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn ice_from_env() -> IceConfig {
    let defaults = IceConfig::default_stun();
    IceConfig {
        stun_urls: env_str("STUN_URLS")
            .map(|v| split_list(&v))
            .unwrap_or(defaults.stun_urls),
        turn_urls: env_str("TURN_URLS")
            .map(|v| split_list(&v))
            .unwrap_or_default(),
        turn_secret: env_str("TURN_SECRET"),
        turn_ttl_secs: env_or("TURN_TTL_SECS", defaults.turn_ttl_secs),
    }
}

/// `easy-call healthcheck`: exit 0 if the local server answers /healthz.
/// Used by Docker, since the image has no shell or curl.
fn healthcheck() -> i32 {
    use std::io::{Read, Write};
    let bind: SocketAddr = env_or("BIND", "0.0.0.0:8080".parse().unwrap());
    let addr = SocketAddr::from(([127, 0, 0, 1], bind.port()));
    let timeout = Duration::from_secs(3);
    let Ok(mut s) = std::net::TcpStream::connect_timeout(&addr, timeout) else {
        return 1;
    };
    let _ = s.set_read_timeout(Some(timeout));
    if s.write_all(b"GET /healthz HTTP/1.0\r\nHost: localhost\r\n\r\n")
        .is_err()
    {
        return 1;
    }
    let mut buf = [0u8; 16];
    match s.read(&mut buf) {
        Ok(n) if buf[..n].starts_with(b"HTTP/1.1 200") || buf[..n].starts_with(b"HTTP/1.0 200") => {
            0
        }
        _ => 1,
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = term => {},
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("healthcheck") {
        std::process::exit(healthcheck());
    }
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime")
        .block_on(serve());
}

async fn serve() {
    let bind: SocketAddr = env_or("BIND", "0.0.0.0:8080".parse().unwrap());
    let defaults = Config::default();
    let config = Config {
        trust_proxy: env_or("TRUST_PROXY", false),
        create_limit: env_or("CREATE_LIMIT", defaults.create_limit),
        create_window_secs: env_or("CREATE_WINDOW_SECS", defaults.create_window_secs),
        max_rooms: env_or("MAX_ROOMS", defaults.max_rooms),
        base_path: env_str("BASE_PATH").unwrap_or_default(),
        ice: ice_from_env(),
    };
    let turn = if config.ice.turn_secret.is_some() && !config.ice.turn_urls.is_empty() {
        "on"
    } else {
        "off"
    };
    eprintln!(
        "easy-call: base path {:?}, trust proxy {}, TURN {}",
        easy_call::web::base_href(&config.base_path),
        config.trust_proxy,
        turn
    );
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

    let app = easy_call::app(state);
    let listener = tokio::net::TcpListener::bind(bind)
        .await
        .expect("bind failed");
    eprintln!("easy-call listening on {bind}");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
    .expect("server error");
}
