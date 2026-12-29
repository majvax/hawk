//! The pages the relay serves beside its API: the dashboard, the website
//! (what Hawk is, and its docs), both, or none. `HAWK_FRONTEND` says which.
//!
//! With both, the website has `/` and `/docs`, and the dashboard `/dashboard`
//! with everything else. With the dashboard alone, it's at `/` too, as it
//! always was, with a copy of the docs.

use std::path::{Path, PathBuf};

use axum::Router;
use axum::extract::{Path as UrlPath, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use tower_http::services::{ServeDir, ServeFile};
use tracing::warn;

use crate::AppState;
use crate::api::{Confirmed, confirm_email};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    pub dashboard: bool,
    pub website: bool,
}

impl Choice {
    /// `HAWK_FRONTEND`: `dashboard`, `website`, both with a comma, or
    /// `none`. Without it, the dashboard, as before there was a choice.
    pub fn parse(text: Option<&str>) -> Result<Self, String> {
        let text = text.unwrap_or_default().trim();
        if text.is_empty() {
            return Ok(Self { dashboard: true, website: false });
        }
        let mut choice = Self { dashboard: false, website: false };
        if text == "none" {
            return Ok(choice);
        }
        for part in text.split(',').map(str::trim) {
            match part {
                "dashboard" => choice.dashboard = true,
                "website" => choice.website = true,
                _ => return Err(format!("HAWK_FRONTEND: \"{part}\" isn't dashboard, website or none")),
            }
        }
        Ok(choice)
    }
}

/// The folders to serve; None for what isn't.
#[derive(Debug, Clone)]
pub struct Frontend {
    dashboard: Option<PathBuf>,
    website: Option<PathBuf>,
}

impl Frontend {
    /// What was chosen, of what's there: a missing folder is left out, with
    /// a warning, so the relay itself still runs.
    pub fn new(choice: Choice, dashboard: &Path, website: &Path) -> Self {
        let there = |chosen: bool, name: &str, folder: &Path| {
            if chosen && !folder.join("index.html").exists() {
                warn!("no {name} to serve: there's no index.html in {}", folder.display());
                return None;
            }
            chosen.then(|| folder.to_path_buf())
        };
        Self {
            dashboard: there(choice.dashboard, "dashboard", dashboard),
            website: there(choice.website, "website", website),
        }
    }

    pub fn has_dashboard(&self) -> bool {
        self.dashboard.is_some()
    }

    /// `router` with these pages under whatever it doesn't answer itself.
    pub fn serve(&self, router: Router<AppState>) -> Router<AppState> {
        let index = |folder: &Path| ServeFile::new(folder.join("index.html"));
        // Links the relay prints and mails lead to the dashboard. Without
        // it, they still have to say or do something.
        let router = match self.dashboard {
            Some(_) => router,
            None => router
                .route("/invite/{token}", get(invite_page))
                .route("/verify/{token}", get(verify_page).post(verify)),
        };
        match (&self.dashboard, &self.website) {
            (Some(dashboard), None) => {
                router.fallback_service(ServeDir::new(dashboard).fallback(index(dashboard)))
            }
            (None, Some(website)) => router
                .route_service("/docs", index(website))
                .route_service("/docs/{*page}", index(website))
                .fallback_service(ServeDir::new(website).not_found_service(index(website))),
            (Some(dashboard), Some(website)) => router
                .route_service("/docs", index(website))
                .route_service("/docs/{*page}", index(website))
                .fallback_service(ServeDir::new(website).fallback(ServeDir::new(dashboard).fallback(index(dashboard)))),
            (None, None) => router.route("/", get(home_page)),
        }
    }
}

// ---- the pages of a relay without a dashboard ---------------------------------------------

/// A page of a few lines, with nothing to load. `body` is written here, never
/// by a visitor.
fn page(status: StatusCode, title: &str, body: &str) -> Response {
    let html = format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width\"><title>{title} · Hawk</title>\
         <style>body{{background:#08090a;color:#f1f3f5;font:16px/1.5 system-ui,sans-serif;max-width:32rem;\
         margin:20vh auto;padding:0 1.5rem}}h1{{font-size:1.4rem}}p{{color:#9ca3af}}button{{font:inherit;\
         font-weight:600;padding:.6rem 1.2rem;border:0;background:#00d5df;color:#08090a;cursor:pointer}}</style>\
         <h1>{title}</h1>{body}</html>"
    );
    let mut response = (status, Html(html)).into_response();
    let headers = response.headers_mut();
    // The address holds a secret, for these pages alone.
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    response
}

async fn home_page() -> Response {
    page(
        StatusCode::OK,
        "A Hawk relay",
        "<p>There are no pages here. Open the Hawk app and give it this relay's address.</p>",
    )
}

async fn invite_page() -> Response {
    page(
        StatusCode::OK,
        "You're invited",
        "<p>This relay has no dashboard, so your account is made in the Hawk app. Copy this page's address, \
         then in the app choose to make an account from an invite, and paste it.</p>",
    )
}

/// Asks first: mail scanners open every link, and that mustn't use it up.
async fn verify_page() -> Response {
    page(
        StatusCode::OK,
        "Confirm your email address",
        "<p>Press the button if you have an account on this relay.</p><form method=\"post\"><button>Confirm</button></form>",
    )
}

async fn verify(State(state): State<AppState>, UrlPath(token): UrlPath<String>) -> Response {
    match confirm_email(&state, &token).await {
        Ok(Confirmed { approval: false }) => {
            page(StatusCode::OK, "Address confirmed", "<p>You can sign in now, and close this page.</p>")
        }
        Ok(Confirmed { approval: true }) => page(
            StatusCode::OK,
            "Address confirmed",
            "<p>Whoever runs this relay still has to approve your account. You'll get an email.</p>",
        ),
        Err(error) => {
            let status = error.into_response().status();
            page(status, "That didn't work", "<p>The link has expired or was already used. Sign in to get a new one.</p>")
        }
    }
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    use super::*;

    #[test]
    fn the_setting_says_what_is_served() {
        let choice = |dashboard, website| Ok(Choice { dashboard, website });
        assert_eq!(Choice::parse(None), choice(true, false));
        assert_eq!(Choice::parse(Some(" ")), choice(true, false));
        assert_eq!(Choice::parse(Some("dashboard")), choice(true, false));
        assert_eq!(Choice::parse(Some("website")), choice(false, true));
        assert_eq!(Choice::parse(Some("website, dashboard")), choice(true, true));
        assert_eq!(Choice::parse(Some("none")), choice(false, false));
        for wrong in ["both", "none,website", "dashboard,"] {
            assert!(Choice::parse(Some(wrong)).unwrap_err().contains("HAWK_FRONTEND"), "{wrong}");
        }
    }

    /// The status and body of a request to a relay that serves this.
    async fn ask(dashboard: bool, website: bool, method: &str, path: &str) -> (u16, String) {
        use std::sync::atomic::{AtomicU32, Ordering};
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        let folder = std::env::temp_dir().join(format!("hawk-frontend-test-{}-{count}", std::process::id()));
        for name in ["dashboard", "website"] {
            std::fs::create_dir_all(folder.join(name).join("assets")).unwrap();
            std::fs::write(folder.join(name).join("index.html"), format!("{name} index")).unwrap();
            std::fs::write(folder.join(name).join(format!("assets/{name}.js")), format!("{name} script")).unwrap();
        }
        let choice = Choice { dashboard, website };
        let frontend = Frontend::new(choice, &folder.join("dashboard"), &folder.join("website"));
        let (state, _events) = crate::audit::tests::test_state();
        let app = frontend.serve(Router::new().route("/healthz", get(|| async { "ok" }))).with_state(state);
        let request = Request::builder().method(method).uri(path).body(Body::empty()).unwrap();
        let response = app.oneshot(request).await.unwrap();
        let status = response.status().as_u16();
        let body = axum::body::to_bytes(response.into_body(), 1 << 20).await.unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    async fn check(dashboard: bool, website: bool, expected: &[(&str, u16, &str)]) {
        for (path, status, text) in expected {
            let (got, body) = ask(dashboard, website, "GET", path).await;
            assert!(got == *status && body.contains(text), "{dashboard} {website} {path}: {got} {body}");
        }
        assert_eq!(ask(dashboard, website, "GET", "/healthz").await, (200, "ok".into()));
    }

    #[tokio::test]
    async fn the_dashboard_alone_answers_everything() {
        let index = "dashboard index";
        let paths = ["/", "/dashboard", "/docs/relay", "/invite/abc", "/verify/abc"];
        check(true, false, &paths.map(|path| (path, 200, index))).await;
        check(true, false, &[("/assets/dashboard.js", 200, "dashboard script")]).await;
    }

    #[tokio::test]
    async fn the_website_alone_has_its_pages_and_a_word_for_links() {
        check(
            false,
            true,
            &[
                ("/", 200, "website index"),
                ("/docs", 200, "website index"),
                ("/docs/relay", 200, "website index"),
                ("/assets/website.js", 200, "website script"),
                ("/dashboard", 404, "website index"),
                ("/invite/abc", 200, "Hawk app"),
                ("/verify/abc", 200, "<button>"),
            ],
        )
        .await;
    }

    #[tokio::test]
    async fn both_share_the_address() {
        check(
            true,
            true,
            &[
                ("/", 200, "website index"),
                ("/docs", 200, "website index"),
                ("/docs/relay", 200, "website index"),
                ("/dashboard", 200, "dashboard index"),
                ("/invite/abc", 200, "dashboard index"),
                ("/verify/abc", 200, "dashboard index"),
                ("/assets/website.js", 200, "website script"),
                ("/assets/dashboard.js", 200, "dashboard script"),
            ],
        )
        .await;
    }

    #[tokio::test]
    async fn without_pages_links_still_lead_somewhere() {
        check(
            false,
            false,
            &[
                ("/", 200, "A Hawk relay"),
                ("/docs", 404, ""),
                ("/assets/dashboard.js", 404, ""),
                ("/invite/abc", 200, "Hawk app"),
                ("/verify/abc", 200, "<button>"),
            ],
        )
        .await;
        // Opening the link used nothing up; the button does, once.
        assert_eq!(ask(false, false, "POST", "/verify/abc").await.0, 400);
    }

    #[tokio::test]
    async fn a_folder_that_is_missing_is_left_out() {
        let nowhere = Path::new("/nonexistent");
        let frontend = Frontend::new(Choice { dashboard: true, website: true }, nowhere, nowhere);
        assert!(!frontend.has_dashboard() && frontend.website.is_none());
    }
}
