//! The server of sync-mpv.
//!
//! The server keeps rooms in memory and passes messages between their members.
//! It never sees the media. Members connect over a WebSocket at `/ws`. The pages
//! at `/` and `/join/<code>` help people find the app, and `/health` answers
//! `ok` for monitoring.
//!
//! Run it with [`serve`], or build the routes with [`router`] to add them to
//! another program.

pub mod config;
mod connection;
mod hub;
mod pages;

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::Router;
use axum::extract::{ConnectInfo, Path, State, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use sync_mpv_core::limits;
use tokio::net::TcpListener;
use tracing::info;

pub use config::Config;
use hub::Hub;

/// Returns the routes of the server.
///
/// Serve them with `into_make_service_with_connect_info::<SocketAddr>()`, because
/// the server limits wrong room codes per client address.
pub fn router(config: Config) -> Router {
    let hub = Arc::new(Hub::new(config));
    Router::new()
        .route("/", get(home))
        .route("/join/{code}", get(invite))
        .route("/health", get(health))
        .route("/ws", get(websocket))
        .with_state(hub)
}

/// Listens on the configured address and serves until the process gets a stop
/// signal.
///
/// # Errors
///
/// Returns an error if the address cannot be used.
pub async fn serve(config: Config) -> std::io::Result<()> {
    let listener = TcpListener::bind(config.listen).await?;
    info!(address = %listener.local_addr()?, "listening");
    serve_on(listener, config).await
}

/// Serves on a listener that is already bound, until a stop signal.
///
/// # Errors
///
/// Returns an error if serving fails.
pub async fn serve_on(listener: TcpListener, config: Config) -> std::io::Result<()> {
    let service = router(config).into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, service)
        .with_graceful_shutdown(stop_signal())
        .await
}

async fn stop_signal() {
    let interrupt = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut terminate =
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(terminate) => terminate,
                Err(_) => {
                    let _ = interrupt.await;
                    return;
                }
            };
        tokio::select! {
            _ = interrupt => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = interrupt.await;
    }
    info!("stopping");
}

async fn home(State(hub): State<Arc<Hub>>, headers: HeaderMap) -> Response {
    let host = pages::host(&headers, hub.config().trust_proxy);
    let links = pages::Links {
        host: &host,
        download: hub.config().download_url.as_deref(),
    };
    Html(pages::home(links)).into_response()
}

async fn invite(
    State(hub): State<Arc<Hub>>,
    headers: HeaderMap,
    Path(code): Path<String>,
) -> Response {
    let host = pages::host(&headers, hub.config().trust_proxy);
    let links = pages::Links {
        host: &host,
        download: hub.config().download_url.as_deref(),
    };
    match pages::invite(links, &code) {
        Some(page) => Html(page).into_response(),
        None => (StatusCode::NOT_FOUND, "This is not a valid room code.").into_response(),
    }
}

async fn health(State(hub): State<Arc<Hub>>) -> Response {
    let (rooms, members) = hub.counts();
    let body = format!("ok\nrooms {rooms}\nmembers {members}\n");
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], body).into_response()
}

async fn websocket(
    State(hub): State<Arc<Hub>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    let address = client_address(peer.ip(), &headers, hub.config().trust_proxy);
    upgrade
        .max_message_size(limits::MESSAGE_BYTES)
        .max_frame_size(limits::MESSAGE_BYTES)
        .on_upgrade(move |socket| connection::serve(socket, hub, address))
}

/// Returns the address of the client, from the last hop of `X-Forwarded-For` if
/// the proxy is trusted.
fn client_address(peer: IpAddr, headers: &HeaderMap, trust_proxy: bool) -> IpAddr {
    if !trust_proxy {
        return peer;
    }
    let forwarded = headers
        .get("x-forwarded-for")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.rsplit(',').next())
        .and_then(|last| last.trim().parse().ok());
    forwarded.unwrap_or(peer)
}
