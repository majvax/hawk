//! OVH: <https://eu.api.ovh.com/console/?section=%2Fdomain>.
//!
//! The keys need GET, POST and DELETE on `/domain/zone/<zone>/*`, no more.

use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};

use super::http::Http;
use super::{TTL, check_key, zones};

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Keys {
    #[serde(default = "europe")]
    endpoint: String,
    application_key: String,
    application_secret: String,
    consumer_key: String,
}

fn europe() -> String {
    "ovh-eu".into()
}

impl Keys {
    pub fn check(&self) -> Result<(), String> {
        check_key("application_key", &self.application_key)?;
        check_key("application_secret", &self.application_secret)?;
        check_key("consumer_key", &self.consumer_key)?;
        self.api().map(drop)
    }

    fn api(&self) -> Result<&str, String> {
        match self.endpoint.as_str() {
            "ovh-eu" => Ok("https://eu.api.ovh.com/1.0"),
            "ovh-ca" => Ok("https://ca.api.ovh.com/1.0"),
            "ovh-us" => Ok("https://api.us.ovhcloud.com/1.0"),
            local if cfg!(test) && local.starts_with("http://127.0.0.1:") => Ok(local),
            other => Err(format!("endpoint is ovh-eu, ovh-ca or ovh-us, not {other:?}")),
        }
    }
}

struct Refused {
    status: Option<StatusCode>,
    why: String,
}

impl From<Refused> for String {
    fn from(refused: Refused) -> Self {
        format!("OVH: {}", refused.why)
    }
}

impl From<String> for Refused {
    fn from(why: String) -> Self {
        Self { status: None, why }
    }
}

struct Api<'a> {
    keys: &'a Keys,
    base: &'a str,
    http: Http,
    /// OVH's clock less this one. Requests are signed with the time.
    ahead: i64,
}

impl<'a> Api<'a> {
    async fn connect(keys: &'a Keys) -> Result<Self, String> {
        let (base, http) = (keys.api()?, Http::new()?);
        let (_, time) = http.send(Method::GET, &format!("{base}/auth/time"), HeaderMap::new(), String::new()).await?;
        let time = time.as_i64().ok_or("OVH: its API didn't say the time")?;
        Ok(Self { keys, base, http, ahead: time - crate::auth::now() })
    }

    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value, Refused> {
        let url = format!("{}{path}", self.base);
        let body = body.map(|body| body.to_string()).unwrap_or_default();
        let time = (crate::auth::now() + self.ahead).to_string();
        let mut headers = HeaderMap::new();
        for (name, value) in [
            ("x-ovh-application", self.keys.application_key.as_str()),
            ("x-ovh-consumer", &self.keys.consumer_key),
            ("x-ovh-timestamp", &time),
            ("x-ovh-signature", &signature(self.keys, method.as_str(), &url, &body, &time)),
        ] {
            let mut value = HeaderValue::from_str(value).map_err(|error| error.to_string())?;
            value.set_sensitive(true);
            headers.insert(name, value);
        }
        let (status, answer) = self.http.send(method, &url, headers, body).await?;
        if status.is_success() {
            return Ok(answer);
        }
        let why = answer["message"].as_str().map_or_else(|| format!("its API answered {status}"), str::to_owned);
        Err(Refused { status: Some(status), why })
    }

    async fn refresh(&self, zone: &str) -> Result<(), Refused> {
        self.call(Method::POST, &format!("/domain/zone/{zone}/refresh"), None).await.map(drop)
    }
}

/// As OVH describes it: SHA-1, though not on its own.
fn signature(keys: &Keys, method: &str, url: &str, body: &str, time: &str) -> String {
    let signed = [&keys.application_secret, &keys.consumer_key, method, url, body, time].join("+");
    let digest = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, signed.as_bytes());
    digest.as_ref().iter().fold("$1$".to_owned(), |text, byte| text + &format!("{byte:02x}"))
}

pub async fn add(keys: &Keys, name: &str, value: &str) -> Result<String, String> {
    let api = Api::connect(keys).await?;
    let mut refused = None;
    for (inside, zone) in zones(name) {
        // Only to see whether the zone is there, and the keys are for it.
        match api.call(Method::GET, &format!("/domain/zone/{zone}/record?fieldType=TXT&subDomain={inside}"), None).await {
            Ok(_) => {}
            Err(error) if error.status == Some(StatusCode::NOT_FOUND) => continue,
            // Wrong keys, or keys for another zone, such as the next one.
            Err(error) if error.status == Some(StatusCode::FORBIDDEN) => {
                refused = Some(error);
                continue;
            }
            Err(error) => return Err(error.into()),
        }
        let record = json!({ "fieldType": "TXT", "subDomain": inside, "target": value, "ttl": TTL });
        let added = api.call(Method::POST, &format!("/domain/zone/{zone}/record"), Some(record)).await?;
        let id = format!("{zone}/record/{}", added["id"].as_u64().ok_or("OVH: it didn't say which record it made")?);
        if let Err(error) = api.refresh(zone).await {
            let _ = api.call(Method::DELETE, &format!("/domain/zone/{id}"), None).await;
            return Err(error.into());
        }
        return Ok(id);
    }
    Err(refused.map_or_else(|| format!("OVH: this account has no DNS zone for {name}"), String::from))
}

pub async fn remove(keys: &Keys, id: &str) -> Result<(), String> {
    let api = Api::connect(keys).await?;
    api.call(Method::DELETE, &format!("/domain/zone/{id}"), None).await?;
    api.refresh(id.split('/').next().unwrap_or(id)).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::Router;
    use axum::extract::{Request, State};
    use axum::response::IntoResponse;

    use super::*;

    fn keys(endpoint: &str) -> Keys {
        let [application_key, application_secret, consumer_key] = ["key", "secret", "consumer"].map(str::to_owned);
        Keys { endpoint: endpoint.into(), application_key, application_secret, consumer_key }
    }

    /// The example in OVH's own documentation of its API.
    #[test]
    fn signs_as_ovh_checks_it() {
        let keys = Keys {
            application_secret: "EXEgWIz07P0HYwtQDs7cNIqCiQaWSuHF".into(),
            consumer_key: "MtSwSrPpNjqfVSmJhLbPyr2i45lSwPU1".into(),
            ..keys("ovh-eu")
        };
        assert_eq!(
            signature(&keys, "GET", "https://eu.api.ovh.com/1.0/domains/", "", "1366560945"),
            "$1$d3705e8afb27a0d2970a322b96550abfc67bb798"
        );
    }

    type Calls = Arc<Mutex<Vec<String>>>;

    /// OVH, with one zone, and keys that are only for it.
    async fn stand_in(State(calls): State<Calls>, request: Request) -> axum::response::Response {
        let (parts, body) = request.into_parts();
        let path = parts.uri.path_and_query().unwrap().to_string();
        if path == "/auth/time" {
            return "1366560945".into_response();
        }
        let body = String::from_utf8(body.collect().await.unwrap().to_bytes().to_vec()).unwrap();
        let header = |name: &str| parts.headers[name].to_str().unwrap().to_owned();
        let url = format!("http://{}{path}", header("host"));
        let time = header("x-ovh-timestamp");
        assert!((1366560945..1366560955).contains(&time.parse::<i64>().unwrap()), "{time}");
        assert_eq!(header("x-ovh-signature"), signature(&keys(""), parts.method.as_str(), &url, &body, &time));
        calls.lock().unwrap().push(format!("{} {path} {body}", parts.method));
        if !path.starts_with("/domain/zone/example.com/") {
            let said = json!({ "message": "This call has not been granted" });
            return (StatusCode::FORBIDDEN, axum::Json(said)).into_response();
        }
        match (parts.method.as_str(), path.ends_with("/record")) {
            ("POST", true) => axum::Json(json!({ "id": 42 })).into_response(),
            ("GET", _) => axum::Json(json!([])).into_response(),
            _ => "null".into_response(),
        }
    }

    use http_body_util::BodyExt;

    async fn serve() -> (Keys, Calls) {
        let calls = Calls::default();
        let router = Router::new().fallback(stand_in).with_state(calls.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let keys = keys(&format!("http://{}", listener.local_addr().unwrap()));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        (keys, calls)
    }

    #[tokio::test]
    async fn adds_and_removes_with_keys_for_one_zone() {
        let (keys, calls) = serve().await;
        let id = add(&keys, "_acme-challenge.relay.example.com", "proof").await.unwrap();
        remove(&keys, &id).await.unwrap();
        let zone = "/domain/zone/example.com";
        let calls = calls.lock().unwrap().clone();
        assert!(calls[0].starts_with("GET /domain/zone/relay.example.com/record?"), "{calls:?}");
        assert_eq!(calls[1], format!("GET {zone}/record?fieldType=TXT&subDomain=_acme-challenge.relay "));
        let (made, body) = calls[2].split_once(" {").unwrap();
        assert_eq!(made, format!("POST {zone}/record"));
        let body: Value = serde_json::from_str(&format!("{{{body}")).unwrap();
        assert_eq!(
            body,
            json!({ "fieldType": "TXT", "subDomain": "_acme-challenge.relay", "target": "proof", "ttl": 120 })
        );
        assert_eq!(calls[3..], [
            format!("POST {zone}/refresh "),
            format!("DELETE {zone}/record/42 "),
            format!("POST {zone}/refresh "),
        ]);
    }

    #[tokio::test]
    async fn says_what_ovh_said() {
        let (keys, _) = serve().await;
        let error = add(&keys, "_acme-challenge.relay.example.org", "proof").await.unwrap_err();
        assert_eq!(error, "OVH: This call has not been granted");
    }
}
