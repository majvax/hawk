//! The relay's own log: its format, and which request a line is about.
//!
//! `HAWK_LOG_FORMAT=json` writes one JSON object per line, for a log
//! collector. In either format, whatever is logged while answering a request,
//! or later on the WebSocket it became, carries that request's id, route and
//! client address, and the account once it's known. The id is also sent back
//! as `x-request-id`, so an error someone saw can be found here.
//!
//! No token or code belongs in a log. The path is left out, only the route it
//! matched is logged: an invite link has its token in the path. The WebSocket
//! library is kept quiet whatever `RUST_LOG` says, as at its most detailed it
//! logs each message it carries. The one exception is on purpose: the link
//! that creates the admin account of a new relay, which has no other way to
//! reach whoever is setting it up.

use std::net::SocketAddr;
use std::time::Instant;

use axum::extract::{ConnectInfo, MatchedPath, Request};
use axum::http::{HeaderName, HeaderValue};
use axum::middleware::Next;
use axum::response::Response;
use tracing::{Instrument, Span, debug, error_span, field};
use tracing_subscriber::EnvFilter;
use uuid::Uuid;

const REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Text,
    Json,
}

impl Format {
    /// `HAWK_LOG_FORMAT`.
    pub fn parse(text: Option<&str>) -> Result<Self, String> {
        match text.map(str::trim).unwrap_or_default() {
            "" | "text" => Ok(Self::Text),
            "json" => Ok(Self::Json),
            other => Err(format!("HAWK_LOG_FORMAT has to be text or json, not {other:?}")),
        }
    }
}

/// `RUST_LOG`, `info` when it's missing or makes no sense.
fn filter(directives: Option<&str>) -> EnvFilter {
    let filter = directives
        .and_then(|directives| EnvFilter::try_new(directives).ok())
        .unwrap_or_else(|| EnvFilter::new("info"));
    ["tungstenite=info", "tokio_tungstenite=info"]
        .into_iter()
        .filter_map(|directive| directive.parse().ok())
        .fold(filter, EnvFilter::add_directive)
}

pub fn init(format: Format) {
    let log = tracing_subscriber::fmt().with_env_filter(filter(std::env::var("RUST_LOG").ok().as_deref()));
    match format {
        Format::Text => log.init(),
        Format::Json => log.json().flatten_event(true).with_span_list(false).init(),
    }
}

/// Middleware: puts everything logged about a request under its id. How it
/// was answered is logged at debug.
pub async fn track(request: Request, next: Next) -> Response {
    let id = Uuid::new_v4().simple().to_string();
    let route = request.extensions().get::<MatchedPath>().map_or("other", MatchedPath::as_str);
    // The highest level, so it's there for a warning with RUST_LOG=warn.
    let span = error_span!(
        "request",
        id,
        method = %request.method(),
        route,
        client = field::Empty,
        user_id = field::Empty
    );
    if let Some(ConnectInfo(client)) = request.extensions().get::<ConnectInfo<SocketAddr>>() {
        span.record("client", field::display(client.ip()));
    }
    let started = Instant::now();
    let mut response = next.run(request).instrument(span.clone()).await;
    let ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    span.in_scope(|| debug!(status = response.status().as_u16(), ms, "answered"));
    if let Ok(id) = HeaderValue::from_str(&id) {
        response.headers_mut().insert(REQUEST_ID, id);
    }
    response
}

/// Notes whose request it is, once its session is known.
pub fn note_user(user_id: i64) {
    Span::current().record("user_id", user_id);
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    use axum::body::Body;
    use axum::routing::get;
    use axum::{Router, middleware};
    use serde_json::Value;
    use tower::ServiceExt;
    use tracing::warn;

    use super::*;

    #[derive(Clone, Default)]
    struct Written(Arc<Mutex<Vec<u8>>>);

    impl Write for Written {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn formats() {
        assert_eq!(Format::parse(None), Ok(Format::Text));
        assert_eq!(Format::parse(Some(" json ")), Ok(Format::Json));
        assert!(Format::parse(Some("xml")).is_err());
    }

    #[test]
    fn the_socket_library_stays_quiet() {
        for directives in ["trace", "tungstenite=trace", "tokio_tungstenite=trace,info"] {
            let text = filter(Some(directives)).to_string();
            assert!(!text.contains("tungstenite=trace"), "{text}");
            assert!(text.contains("tokio_tungstenite=info"), "{text}");
        }
        assert!(filter(Some("not=a=filter")).to_string().contains("info"));
    }

    /// A line logged by a handler says which request it was for, and a token
    /// in the path isn't in any of them.
    #[tokio::test]
    async fn lines_carry_their_request() {
        let written = Written::default();
        let out = written.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter(filter(Some("debug")))
            .json()
            .flatten_event(true)
            .with_span_list(false)
            .with_writer(move || out.clone())
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);

        let handler = || async {
            note_user(7);
            warn!("something");
        };
        let app = Router::new().route("/api/invites/{token}", get(handler)).layer(middleware::from_fn(track));
        let mut request = Request::get("/api/invites/sekrit").body(Body::empty()).unwrap();
        request.extensions_mut().insert(ConnectInfo(SocketAddr::from(([203, 0, 113, 9], 5))));
        let response = app.oneshot(request).await.unwrap();

        let text = String::from_utf8(written.0.lock().unwrap().clone()).unwrap();
        assert!(!text.contains("sekrit"), "{text}");
        let lines: Vec<Value> = text.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!((lines[0]["message"].as_str(), lines[1]["message"].as_str()), (Some("something"), Some("answered")));
        assert_eq!(lines[1]["status"], 200);
        for line in &lines {
            let span = &line["span"];
            assert_eq!(span["id"].as_str(), response.headers()[REQUEST_ID].to_str().ok());
            assert_eq!((&span["route"], &span["client"]), (&"/api/invites/{token}".into(), &"203.0.113.9".into()));
            assert_eq!(span["user_id"], 7);
        }
    }
}
