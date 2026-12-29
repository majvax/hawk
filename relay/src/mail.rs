//! Outgoing email: verification links, and notices when something about an
//! account's security changes. Optional: with no SMTP server configured
//! the relay sends nothing, and email addresses are taken as given.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use lettre::message::Mailbox;
use lettre::message::header::ContentType;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use tracing::{info, warn};

pub const VERIFICATION_TTL: time::Duration = time::Duration::hours(24);

pub struct Mailer {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
    /// Where links in emails point: the dashboard's address.
    base_url: String,
    resends: ResendLimiter,
    /// To whom and about what, instead of sending it.
    #[cfg(test)]
    pub sent: Mutex<Vec<(String, String, String)>>,
}

impl Mailer {
    /// `HAWK_SMTP_URL` (e.g. `smtps://user:password@mail.example.com:465`,
    /// or `smtp://...?tls=required` for STARTTLS) and `HAWK_MAIL_FROM`.
    /// Neither set: no mailer. Only one set is a mistake worth stopping for.
    pub fn from_env(base_url: &str) -> Result<Option<Self>, String> {
        let url = std::env::var("HAWK_SMTP_URL").ok().filter(|url| !url.is_empty());
        let from = std::env::var("HAWK_MAIL_FROM").ok().filter(|from| !from.is_empty());
        let (url, from) = match (url, from) {
            (None, None) => {
                info!("no HAWK_SMTP_URL: email addresses are not verified and no notices are sent");
                return Ok(None);
            }
            (Some(url), Some(from)) => (url, from),
            _ => return Err("set both HAWK_SMTP_URL and HAWK_MAIL_FROM, or neither".into()),
        };
        let transport = AsyncSmtpTransport::<Tokio1Executor>::from_url(&url)
            .map_err(|error| format!("invalid HAWK_SMTP_URL: {error}"))?
            .build();
        let from = from.parse().map_err(|error| format!("invalid HAWK_MAIL_FROM: {error}"))?;
        Ok(Some(Self {
            transport,
            from,
            base_url: base_url.to_owned(),
            resends: ResendLimiter::default(),
            #[cfg(test)]
            sent: Mutex::default(),
        }))
    }

    #[cfg(test)]
    pub fn that_keeps_them() -> Self {
        Self {
            transport: AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous("127.0.0.1").build(),
            from: "hawk@example.com".parse().unwrap(),
            base_url: "https://relay.example.com".into(),
            resends: ResendLimiter::default(),
            sent: Mutex::default(),
        }
    }

    /// Sends in the background: a slow or broken mail server never holds up
    /// a request, and a failure is logged, not shown.
    fn send(&self, to: &str, subject: &str, body: String) {
        #[cfg(test)]
        return self.sent.lock().unwrap().push((to.to_owned(), subject.to_owned(), body));
        #[cfg(not(test))]
        self.send_now(to, subject, body);
    }

    #[cfg_attr(test, allow(dead_code))]
    fn send_now(&self, to: &str, subject: &str, body: String) {
        let message = to.parse::<Mailbox>().map_err(|error| error.to_string()).and_then(|to| {
            Message::builder()
                .from(self.from.clone())
                .to(to)
                .subject(subject)
                .header(ContentType::TEXT_PLAIN)
                .body(body)
                .map_err(|error| error.to_string())
        });
        let message = match message {
            Ok(message) => message,
            Err(error) => {
                warn!(%error, "mail: couldn't build message");
                return;
            }
        };
        let transport = self.transport.clone();
        let subject = subject.to_owned();
        tokio::spawn(async move {
            if let Err(error) = transport.send(message).await {
                warn!(%error, %subject, "mail: sending failed");
            }
        });
    }

    pub fn send_verification(&self, to: &str, token: &str) {
        let link = format!("{}/verify/{token}", self.base_url);
        self.send(
            to,
            "Confirm your email address",
            format!(
                "Someone created a Hawk account at {base} with this address.\n\n\
                 If it was you, open this link within 24 hours to confirm it:\n\n{link}\n\n\
                 If it wasn't, ignore this email: nothing is done with the account until it's confirmed.\n",
                base = self.base_url
            ),
        );
    }

    /// Someone asked for an account with an address that has one.
    pub fn send_taken(&self, to: &str) {
        let body = format!(
            "Someone asked for a Hawk account at {base} with this address. It already has one, or has already \
             asked for one.\n\nIf it was you, sign in instead. If it wasn't, there's nothing to do: they \
             weren't told, and nothing changed.\n",
            base = self.base_url
        );
        self.send(to, "You already have a Hawk account", body);
    }

    /// To those who can approve. Not who: what a stranger typed isn't put in
    /// an email.
    pub fn send_asked(&self, to: &str) {
        let body = format!(
            "Someone waits for you to approve their Hawk account at {base}.\n\n\
             See the Admin tab, under Asking to join. You're told at most once an hour.\n",
            base = self.base_url
        );
        self.send(to, "Someone asks to join your Hawk relay", body);
    }

    pub fn send_answer(&self, to: &str, approved: bool) {
        let base = &self.base_url;
        let (subject, body) = if approved {
            ("Your Hawk account is ready", format!("Your account at {base} was approved: you can sign in now.\n"))
        } else {
            (
                "Your Hawk account wasn't approved",
                format!("Whoever runs {base} didn't approve your account, and what you entered is deleted.\n"),
            )
        };
        self.send(to, subject, body);
    }

    /// Tells the account holder that something about their sign-in changed,
    /// or of a sign-in from somewhere new, so one that isn't theirs doesn't
    /// go unnoticed. No links: a
    /// notice never asks the reader to act through it.
    pub fn send_notice(&self, to: &str, what: &str) {
        self.send(
            to,
            "Security notice for your Hawk account",
            format!(
                "{what}\n\nAccount: {to}\nServer: {base}\n\n\
                 If this was you, there's nothing to do. If it wasn't, sign in, check your sessions and \
                 second factors in Settings, and change your password; or ask the relay's admin for help.\n",
                base = self.base_url
            ),
        );
    }

    /// An alert about a machine. Waits for how it went, which the account can
    /// see.
    pub async fn send_alert(&self, to: &str, what: &str, at: &str) -> Result<(), String> {
        let body = format!(
            "{what}\n\nWhen: {at}\nServer: {base}\n\n\
             You asked for this in your Hawk account, under Alerts.\n",
            base = self.base_url
        );
        let message = Message::builder()
            .from(self.from.clone())
            .to(to.parse::<Mailbox>().map_err(|error| error.to_string())?)
            .subject(what)
            .header(ContentType::TEXT_PLAIN)
            .body(body)
            .map_err(|error| error.to_string())?;
        // What a mail server says is for the log: it may name the account
        // the server sends with.
        self.transport.send(message).await.map(drop).map_err(|error| {
            warn!(%error, "mail: sending an alert failed");
            "the mail server didn't take it".to_owned()
        })
    }

    /// Whether this account may be sent a verification link now, counting
    /// it if so.
    pub fn take_send(&self, user_id: i64) -> bool {
        self.resends.take(user_id)
    }
}

/// One verification email a minute and five an hour per account.
#[derive(Default)]
struct ResendLimiter {
    sent: Mutex<HashMap<i64, Vec<Instant>>>,
}

impl ResendLimiter {
    const MIN_GAP: Duration = Duration::from_secs(60);
    const PER_HOUR: usize = 5;

    fn take(&self, user_id: i64) -> bool {
        let mut sent = self.sent.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        sent.retain(|_, times| times.last().is_some_and(|last| last.elapsed() < Duration::from_secs(3600)));
        let times = sent.entry(user_id).or_default();
        times.retain(|at| at.elapsed() < Duration::from_secs(3600));
        if times.len() >= Self::PER_HOUR || times.last().is_some_and(|last| last.elapsed() < Self::MIN_GAP) {
            return false;
        }
        times.push(Instant::now());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resends_are_spaced_out() {
        let limiter = ResendLimiter::default();
        assert!(limiter.take(1));
        assert!(!limiter.take(1));
        assert!(limiter.take(2));
    }
}
