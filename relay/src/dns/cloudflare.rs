//! Cloudflare: <https://developers.cloudflare.com/api/resources/dns/>.
//!
//! The token needs Zone / DNS / Edit on the one zone, which lets it look the
//! zone up as well.

use axum::http::{HeaderMap, HeaderValue, Method, header};
use serde::Deserialize;
use serde_json::{Value, json};

use super::http::Http;
use super::{TTL, check_key, zones};

const API: &str = "https://api.cloudflare.com/client/v4";

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Keys {
    api_token: String,
}

impl Keys {
    pub fn check(&self) -> Result<(), String> {
        check_key("api_token", &self.api_token)
    }
}

struct Api<'a> {
    keys: &'a Keys,
    base: &'a str,
    http: Http,
}

impl Api<'_> {
    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value, String> {
        let mut token = HeaderValue::from_str(&format!("Bearer {}", self.keys.api_token)).map_err(|e| e.to_string())?;
        token.set_sensitive(true);
        let headers = HeaderMap::from_iter([(header::AUTHORIZATION, token)]);
        let body = body.map(|body| body.to_string()).unwrap_or_default();
        let (status, mut answer) = self.http.send(method, &format!("{}{path}", self.base), headers, body).await?;
        if status.is_success() && answer["success"] == true {
            return Ok(answer["result"].take());
        }
        let said: Vec<&str> =
            answer["errors"].as_array().into_iter().flatten().filter_map(|error| error["message"].as_str()).collect();
        Err(if said.is_empty() { format!("Cloudflare: its API answered {status}") } else { format!("Cloudflare: {}", said.join(", ")) })
    }

    async fn add(&self, name: &str, value: &str) -> Result<String, String> {
        for (_, zone) in zones(name) {
            let found = self.call(Method::GET, &format!("/zones?name={zone}"), None).await?;
            let Some(zone) = found[0]["id"].as_str() else { continue };
            // In quotes, as in a zone file: without them, its dashboard
            // shows a warning.
            let record = json!({ "type": "TXT", "name": name, "content": format!("\"{value}\""), "ttl": TTL });
            let added = self.call(Method::POST, &format!("/zones/{zone}/dns_records"), Some(record)).await?;
            let id = added["id"].as_str().ok_or("Cloudflare: it didn't say which record it made")?;
            return Ok(format!("{zone}/dns_records/{id}"));
        }
        Err(format!("Cloudflare: the token can't see a zone for {name}"))
    }

    async fn remove(&self, id: &str) -> Result<(), String> {
        self.call(Method::DELETE, &format!("/zones/{id}"), None).await.map(drop)
    }
}

pub async fn add(keys: &Keys, name: &str, value: &str) -> Result<String, String> {
    Api { keys, base: API, http: Http::new()? }.add(name, value).await
}

pub async fn remove(keys: &Keys, id: &str) -> Result<(), String> {
    Api { keys, base: API, http: Http::new()? }.remove(id).await
}

#[cfg(test)]
mod tests {
    use axum::extract::{Path, Query};
    use axum::http::StatusCode;
    use axum::routing::{delete, get, post};
    use axum::{Json, Router};

    use super::*;

    type Named = std::collections::HashMap<String, String>;

    async fn find(headers: HeaderMap, Query(asked): Query<Named>) -> (StatusCode, Json<Value>) {
        if headers[header::AUTHORIZATION] != "Bearer good" {
            let errors = json!([{ "code": 9109, "message": "Invalid access token" }]);
            return (StatusCode::FORBIDDEN, Json(json!({ "success": false, "errors": errors, "result": null })));
        }
        let found = if asked["name"] == "example.com" { json!([{ "id": "z1" }]) } else { json!([]) };
        (StatusCode::OK, Json(json!({ "success": true, "errors": [], "result": found })))
    }

    async fn make(Path(zone): Path<String>, Json(record): Json<Value>) -> Json<Value> {
        assert_eq!(zone, "z1");
        let name = "_acme-challenge.relay.example.com";
        assert_eq!(record, json!({ "type": "TXT", "name": name, "content": "\"proof\"", "ttl": 120 }));
        Json(json!({ "success": true, "result": { "id": "r1" } }))
    }

    async fn unmake(Path(ids): Path<(String, String)>) -> Json<Value> {
        assert_eq!(ids, ("z1".into(), "r1".into()));
        Json(json!({ "success": true, "result": { "id": "r1" } }))
    }

    #[tokio::test]
    async fn adds_removes_and_says_what_went_wrong() {
        let router = Router::new()
            .route("/zones", get(find))
            .route("/zones/{zone}/dns_records", post(make))
            .route("/zones/{zone}/dns_records/{record}", delete(unmake));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

        let keys = Keys { api_token: "good".into() };
        let api = Api { keys: &keys, base: &base, http: Http::new().unwrap() };
        let id = api.add("_acme-challenge.relay.example.com", "proof").await.unwrap();
        api.remove(&id).await.unwrap();
        let error = api.add("_acme-challenge.relay.example.org", "proof").await.unwrap_err();
        assert!(error.contains("can't see a zone"), "{error}");
        let keys = Keys { api_token: "bad".into() };
        let api = Api { keys: &keys, base: &base, http: Http::new().unwrap() };
        let error = api.add("_acme-challenge.relay.example.com", "proof").await.unwrap_err();
        assert_eq!(error, "Cloudflare: Invalid access token");
    }
}
