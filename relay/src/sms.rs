//! Alerts as text messages, through a service the relay's admin has an
//! account with: Twilio, or one that takes the same request.
//!
//! Each one costs the admin money and lands on someone's phone. So a number
//! is only written to once whoever added it has typed the code sent there,
//! and there's a limit for an account and for the whole relay.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::http::{Request, header};
use base64::Engine;
use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use percent_encoding::percent_decode_str;
use serde_json::Value;
use tracing::{info, warn};
use url::Url;
use url::form_urlencoded::Serializer;

use crate::machine_alerts::{Http, TIMEOUT, http_client};

const DAY: Duration = Duration::from_secs(86_400);
/// What one account may cause in a day.
const ALERTS_A_DAY: usize = 20;
const CODES_A_DAY: usize = 5;
/// Everything the relay sends in a day, unless its admin says otherwise.
const USUAL_A_DAY: usize = 100;
/// What fits in one message, in the plainest alphabet.
const LONGEST: usize = 160;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Purpose {
    Alert,
    Code,
}

pub struct Texts {
    http: Http,
    /// Without the account in it.
    url: Url,
    authorization: String,
    from: String,
    a_day: usize,
    sent: Mutex<HashMap<(i64, Purpose), Vec<Instant>>>,
}

impl Texts {
    /// `HAWK_SMS_URL`, with the account as its user and password, and
    /// `HAWK_SMS_FROM`. Neither set: no text messages. Only one set is a
    /// mistake worth stopping for.
    pub fn from_env() -> Result<Option<Self>, String> {
        let set = |name| std::env::var(name).ok().filter(|value: &String| !value.is_empty());
        let (url, from) = match (set("HAWK_SMS_URL"), set("HAWK_SMS_FROM")) {
            (None, None) => return Ok(None),
            (Some(url), Some(from)) => (url, from),
            _ => return Err("set both HAWK_SMS_URL and HAWK_SMS_FROM, or neither".into()),
        };
        let a_day = match set("HAWK_SMS_PER_DAY") {
            None => USUAL_A_DAY,
            Some(count) => count.parse().map_err(|_| "HAWK_SMS_PER_DAY isn't a number")?,
        };
        let texts = Self::new(&url, from, a_day)?;
        info!(host = texts.url.host_str(), a_day, "alerts can go out as text messages");
        Ok(Some(texts))
    }

    /// An error never repeats the address: it has the password in it.
    pub fn new(url: &str, from: String, a_day: usize) -> Result<Self, String> {
        let mut url = Url::parse(url).map_err(|error| format!("invalid HAWK_SMS_URL: {error}"))?;
        if !matches!(url.scheme(), "https" | "http") || url.host().is_none() {
            return Err("HAWK_SMS_URL has to start with https:// or http://".into());
        }
        let decoded = |text: &str| percent_decode_str(text).decode_utf8_lossy().into_owned();
        let (user, password) = (decoded(url.username()), url.password().map(decoded));
        let Some(password) = password.filter(|_| !user.is_empty()) else {
            return Err("HAWK_SMS_URL needs the service's account in it: https://user:password@…".into());
        };
        let account = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"));
        // Can't fail: it has a host.
        let _ = url.set_username("");
        let _ = url.set_password(None);
        // The admin chose this address, so it may be one at home.
        let http = http_client(true)?;
        Ok(Self { http, url, authorization: format!("Basic {account}"), from, a_day, sent: Mutex::default() })
    }

    /// Whether one more may go out for this account, counting it.
    pub fn take(&self, user_id: i64, purpose: Purpose) -> Result<(), String> {
        let mut sent = self.sent.lock().unwrap_or_else(PoisonError::into_inner);
        sent.retain(|_, times| {
            times.retain(|at| at.elapsed() < DAY);
            !times.is_empty()
        });
        if sent.values().map(Vec::len).sum::<usize>() >= self.a_day {
            warn!("no more text messages today: HAWK_SMS_PER_DAY is reached");
            return Err("this server has sent all the text messages it may in a day".into());
        }
        let most = match purpose {
            Purpose::Alert => ALERTS_A_DAY,
            Purpose::Code => CODES_A_DAY,
        };
        let times = sent.entry((user_id, purpose)).or_default();
        if times.len() >= most {
            return Err(format!("an account can cause {most} of these text messages a day"));
        }
        times.push(Instant::now());
        Ok(())
    }

    pub async fn send(&self, to: &str, text: &str) -> Result<(), String> {
        let text: String = text.chars().take(LONGEST).collect();
        let form = Serializer::new(String::new())
            .append_pair("To", to)
            .append_pair("From", &self.from)
            .append_pair("Body", &text)
            .finish();
        let request = Request::post(self.url.as_str())
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .header(header::AUTHORIZATION, &self.authorization)
            .header(header::USER_AGENT, "hawk-relay")
            .body(Full::new(Bytes::from(form)))
            .map_err(|error| error.to_string())?;
        let call = async {
            let response = self.http.request(request).await.map_err(|error| {
                warn!(error = %crate::acme::with_causes(&error), "the text message service can't be reached");
                "the text message service can't be reached".to_owned()
            })?;
            let status = response.status();
            let body = Limited::new(response.into_body(), 64 * 1024).collect().await.map(|body| body.to_bytes());
            if status.is_success() {
                return Ok(());
            }
            // Its words are for the admin; its code says which they are.
            let answer: Value = body.ok().and_then(|body| serde_json::from_slice(&body).ok()).unwrap_or_default();
            warn!(%status, code = %answer["code"], "the text message service refused a message");
            Err(format!("the text message service answered {status}"))
        };
        tokio::time::timeout(TIMEOUT, call)
            .await
            .unwrap_or_else(|_| Err("the text message service didn't answer in time".into()))
    }
}

/// A phone number with its country, however it's spaced: `+33612345678`.
pub fn number(typed: &str) -> Option<String> {
    let kept: String = typed.trim().chars().filter(|char| !matches!(char, ' ' | '\u{a0}' | '-' | '.' | '(' | ')')).collect();
    let digits = kept.strip_prefix('+').or_else(|| kept.strip_prefix("00"))?;
    let fine = (8..=15).contains(&digits.len()) && digits.bytes().all(|byte| byte.is_ascii_digit());
    (fine && !digits.starts_with('0')).then(|| format!("+{digits}"))
}

/// Enough of a number to tell it from another.
pub fn masked(number: &str) -> String {
    format!("…{}", &number[number.len().saturating_sub(3)..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_has_its_country() {
        for typed in ["+33 6 12 34 56 78", "0033612345678", "+33-6.12(34)5678", " +33612345678 "] {
            assert_eq!(number(typed).as_deref(), Some("+33612345678"), "{typed}");
        }
        for typed in ["0612345678", "+0612345678", "+33", "+1234567890123456", "+33 six", "+33612345678&To=+1", "", "+３３６１２３４５６"] {
            assert_eq!(number(typed), None, "{typed}");
        }
        assert_eq!(masked("+33612345678"), "…678");
    }

    #[test]
    fn the_account_is_taken_out_of_the_address() {
        let texts = Texts::new("https://AC1:s%40crt@api.example.com/Messages.json", "+1555".into(), 5).unwrap();
        assert_eq!(texts.url.as_str(), "https://api.example.com/Messages.json");
        assert_eq!(texts.authorization, "Basic QUMxOnNAY3J0");
        for wrong in ["https://api.example.com/", "https://AC1@api.example.com/", "ftp://a:hunter2@example.com/", "hunter2"] {
            let why = Texts::new(wrong, "+1555".into(), 5).err().unwrap();
            assert!(!why.contains("hunter2"), "{why}");
        }
    }

    #[test]
    fn a_day_has_its_limits() {
        let texts = Texts::new("https://a:b@example.com/", "+1555".into(), 27).unwrap();
        assert!((0..CODES_A_DAY).all(|_| texts.take(1, Purpose::Code).is_ok()));
        assert!(texts.take(1, Purpose::Code).is_err());
        assert!((0..ALERTS_A_DAY).all(|_| texts.take(1, Purpose::Alert).is_ok()));
        assert!(texts.take(1, Purpose::Alert).is_err());
        assert!((0..2).all(|_| texts.take(2, Purpose::Alert).is_ok()));
        assert!(texts.take(2, Purpose::Alert).unwrap_err().contains("this server"));
    }
}
