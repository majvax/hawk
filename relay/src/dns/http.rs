//! JSON over HTTPS, as every provider's API is. The connection is made with
//! what the certificate's own requests already need.

use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::client::legacy::{Client, connect::HttpConnector};
use hyper_util::rt::TokioExecutor;
use serde_json::Value;

/// More than any answer about one record.
const LONGEST_ANSWER: usize = 1024 * 1024;

pub struct Http(Client<HttpsConnector<HttpConnector>, Full<Bytes>>);

impl Http {
    pub fn new() -> Result<Self, String> {
        let builder = HttpsConnectorBuilder::new()
            .with_provider_and_platform_verifier(rustls::crypto::ring::default_provider())
            .map_err(|error| format!("setting up HTTPS: {error}"))?;
        // Tests talk to a stand-in on this computer.
        let builder = if cfg!(test) { builder.https_or_http() } else { builder.https_only() };
        Ok(Self(Client::builder(TokioExecutor::new()).build(builder.enable_http1().build())))
    }

    /// What came back, whether or not it's good news. An answer that isn't
    /// JSON is null.
    pub async fn send(
        &self,
        method: Method,
        url: &str,
        headers: HeaderMap,
        body: String,
    ) -> Result<(StatusCode, Value), String> {
        let host = url.split('/').nth(2).unwrap_or(url).to_owned();
        let mut request = Request::builder().method(method).uri(url);
        if let Some(all) = request.headers_mut() {
            all.extend(headers);
            all.insert(header::ACCEPT, header::HeaderValue::from_static("application/json"));
            all.insert(header::USER_AGENT, header::HeaderValue::from_static("hawk-relay"));
            if !body.is_empty() {
                all.insert(header::CONTENT_TYPE, header::HeaderValue::from_static("application/json"));
            }
        }
        let request = request.body(Full::new(Bytes::from(body))).map_err(|error| error.to_string())?;
        let response =
            self.0.request(request).await.map_err(|error| format!("{host}: {}", crate::acme::with_causes(&error)))?;
        let status = response.status();
        let body = Limited::new(response.into_body(), LONGEST_ANSWER).collect().await;
        let body = body.map_err(|error| format!("{host}: {error}"))?.to_bytes();
        Ok((status, serde_json::from_slice(&body).unwrap_or(Value::Null)))
    }
}
