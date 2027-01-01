//! The doors of the server: the WebSocket of the game and the files of its browser version.

use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::extract::ws::WebSocketUpgrade;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::map_response;
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::serve::ListenerExt;
use futures_util::StreamExt;
use tokio::net::{TcpListener, TcpSocket};
use tower_http::services::ServeDir;

use crate::{Shared, bench, session};

const MAX_MESSAGE: usize = 16 * 1024;
/// How long downloads may go on once the server stops.
const DOWNLOAD_GRACE: Duration = Duration::from_secs(1);
/// How much the system keeps of what a client has not taken yet, give or take a little. A ping waits
/// behind all of it: a second at 1 Mbit/s. Left to itself, the system goes up to megabytes. On the
/// other hand, no more than this can be on its way at once, which is still 2 MB/s over a long link.
const SEND_BUFFER: u32 = 128 << 10;
/// Connections that may wait to be let in.
const BACKLOG: u32 = 128;

/// Every connection inherits its buffer from the listener.
pub(crate) fn listen(addr: SocketAddr) -> io::Result<TcpListener> {
    let socket = match addr {
        SocketAddr::V4(_) => TcpSocket::new_v4()?,
        SocketAddr::V6(_) => TcpSocket::new_v6()?,
    };
    // Or a server could not come back at once to the port of the last one.
    #[cfg(unix)]
    socket.set_reuseaddr(true)?;
    socket.set_send_buffer_size(SEND_BUFFER)?;
    socket.bind(addr)?;
    socket.listen(BACKLOG)
}

/// Lets clients in until the server stops.
pub(crate) async fn serve(listener: TcpListener, server: Arc<Shared>, web_dir: Option<PathBuf>) {
    let stop = server.stop.clone();
    let stopped = stop.clone();
    // Snapshots are small and must not wait for each other.
    let listener = listener.tap_io(|tcp| {
        if let Err(error) = tcp.set_nodelay(true) {
            tracing::warn!(%error, "cannot switch off Nagle's algorithm");
        }
    });
    let serving = axum::serve(listener, router(server, web_dir))
        .with_graceful_shutdown(async move { stopped.requested().await });
    let grace_is_over = async {
        stop.requested().await;
        tokio::time::sleep(DOWNLOAD_GRACE).await;
    };
    tokio::select! {
        _ = serving.into_future() => {}
        () = grace_is_over => {}
    }
}

fn router(server: Arc<Shared>, web_dir: Option<PathBuf>) -> Router {
    let mut router = Router::new().route("/ws", any(open));
    if server.bench.is_some() {
        router = router.merge(bench::routes());
    }
    let mut router = router.with_state(server);
    if let Some(dir) = web_dir {
        let files = Router::new().fallback_service(ServeDir::new(dir));
        router = router.fallback_service(files.layer(map_response(ask_again)));
    }
    router.layer(map_response(forbid_frames))
}

/// The browser may keep a file, but has to ask whether it is still the same: after a new build, an
/// old page would look for files that are gone.
async fn ask_again(mut file: Response) -> Response {
    let headers = file.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    file
}

/// No other site may show the game in a frame: a click that is meant for that site would count here.
async fn forbid_frames(mut answer: Response) -> Response {
    let headers = answer.headers_mut();
    let nobody = HeaderValue::from_static("frame-ancestors 'none'");
    headers.insert(header::CONTENT_SECURITY_POLICY, nobody);
    // For browsers that do not know the other one.
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    answer
}

async fn open(
    State(server): State<Arc<Shared>>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if !is_own_origin(&headers, server.port) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let visit = Shared::visit(server);
    upgrade
        .max_message_size(MAX_MESSAGE)
        .max_frame_size(MAX_MESSAGE)
        .on_upgrade(async move |socket| {
            let (outgoing, incoming) = socket.split();
            session::run(incoming, outgoing, visit).await;
        })
}

/// Any web page may open a socket to this computer, but the browser tells where the page is from.
/// Only browsers send `Origin`.
pub(crate) fn is_own_origin(headers: &HeaderMap, port: u16) -> bool {
    let own = ["127.0.0.1", "localhost"].map(|host| format!("http://{host}:{port}"));
    headers
        .get_all(header::ORIGIN)
        .iter()
        .all(|origin| own.iter().any(|own| origin == own.as_str()))
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;
    use tokio::time::sleep;

    use super::*;

    /// The more of the content there is in the system, the later a ping gets through.
    #[tokio::test]
    async fn the_system_does_not_enlarge_the_buffer_of_a_busy_connection() {
        let listener = listen("127.0.0.1:0".parse().unwrap()).unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap());
        let (server, client) = tokio::join!(listener.accept(), client);
        let ((mut server, _), mut client) = (server.unwrap(), client.unwrap());
        // The system decides by what goes through.
        let reader = tokio::spawn(async move {
            let mut bytes = vec![0; 16 << 10];
            while let Ok(1..) = client.read(&mut bytes).await {
                sleep(Duration::from_millis(1)).await;
            }
        });
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(500) {
            server.write_all(&[0; 64 << 10]).await.unwrap();
        }
        let server = TcpSocket::from_std_stream(server.into_std().unwrap());
        let size = server.send_buffer_size().unwrap();
        drop(server);
        reader.await.unwrap();
        // Some systems count their own notes too.
        assert!(size <= 2 * SEND_BUFFER, "{size} bytes");
    }
}
