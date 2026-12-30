//! Outgoing email: verification links, and notices when something about an
//! account's security changes. Optional: with no SMTP server configured
//! the relay sends nothing, and email addresses are taken as given.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use lettre::message::{Mailbox, MultiPart};
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use tracing::{info, warn};

use letter::{Letter, Part};

mod letter;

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
    fn send(&self, to: &str, letter: &Letter) {
        #[cfg(test)]
        return self.sent.lock().unwrap().push((to.to_owned(), letter.title.clone(), letter.text()));
        #[cfg(not(test))]
        self.send_now(to, letter);
    }

    fn message(&self, to: &str, letter: &Letter) -> Result<Message, String> {
        Message::builder()
            .from(self.from.clone())
            .to(to.parse::<Mailbox>().map_err(|error| error.to_string())?)
            .subject(&letter.title)
            .multipart(MultiPart::alternative_plain_html(letter.text(), letter.html()))
            .map_err(|error| error.to_string())
    }

    #[cfg_attr(test, allow(dead_code))]
    fn send_now(&self, to: &str, letter: &Letter) {
        let message = match self.message(to, letter) {
            Ok(message) => message,
            Err(error) => {
                warn!(%error, "mail: couldn't build message");
                return;
            }
        };
        let transport = self.transport.clone();
        let subject = letter.title.clone();
        tokio::spawn(async move {
            if let Err(error) = transport.send(message).await {
                warn!(%error, %subject, "mail: sending failed");
            }
        });
    }

    /// Without `https://`, as people say it.
    fn server(&self) -> &str {
        self.base_url.split_once("://").map_or(&*self.base_url, |(_, server)| server).trim_end_matches('/')
    }

    fn dashboard(&self) -> String {
        format!("{}/dashboard", self.base_url.trim_end_matches('/'))
    }

    pub fn send_verification(&self, to: &str, token: &str) {
        let server = self.server();
        let parts = vec![
            Part::Text(format!("Someone made a Hawk account on {server} with this address. If it was you, confirm it.")),
            Part::Button("Confirm my address", format!("{}/verify/{token}", self.base_url)),
            Part::Text("The link works for 24 hours.".to_owned()),
        ];
        let foot = "Wasn't you? Ignore this email: nothing is done with the account until it's confirmed.".to_owned();
        self.send(to, &Letter::new("Confirm your email address", parts, foot));
    }

    /// To whoever a new relay is for.
    pub fn send_first_invite(&self, to: &str, company: Option<&str>, token: &str) {
        let server = self.server();
        let whose = company.map(|name| format!(" of {name}")).unwrap_or_default();
        let mut parts = vec![
            Part::Text(format!("A Hawk relay{whose} was set up on {server}, and you're the first to run it.")),
            Part::Button("Create your account", format!("{}/invite/{token}", self.base_url)),
        ];
        if company.is_some() {
            parts.push(Part::Text("You then make the company's fleet, which its machines go in.".to_owned()));
        }
        parts.push(Part::Text("The link works once, for 7 days, and only with this address.".to_owned()));
        let foot = "Didn't expect it? Ask whoever looks after your servers, or ignore this email.".to_owned();
        self.send(to, &Letter::new("Your Hawk relay is ready", parts, foot));
    }

    /// Someone asked for an account with an address that has one.
    pub fn send_taken(&self, to: &str) {
        let parts = vec![
            Part::Text(format!(
                "Someone asked for a Hawk account on {} with this address. It already has one, or has already asked \
                 for one.",
                self.server()
            )),
            Part::Text("If it was you, sign in instead.".to_owned()),
        ];
        let foot = "Wasn't you? There's nothing to do: they weren't told, and nothing changed.".to_owned();
        self.send(to, &Letter::new("You already have a Hawk account", parts, foot));
    }

    /// To those who can approve. Not who: what a stranger typed isn't put in
    /// an email.
    pub fn send_asked(&self, to: &str) {
        let parts = vec![
            Part::Text(format!("Someone waits for you to approve their account on {}.", self.server())),
            Part::Button("Open the dashboard", self.dashboard()),
            Part::Text("They're in the Admin tab, under Asking to join.".to_owned()),
        ];
        let foot = "You get this because you may approve accounts there, at most once an hour.".to_owned();
        self.send(to, &Letter::new("Someone asks to join your Hawk relay", parts, foot));
    }

    pub fn send_answer(&self, to: &str, approved: bool) {
        let server = self.server();
        let foot = format!("You get this because you asked for an account on {server}.");
        let letter = if approved {
            let parts = vec![
                Part::Text(format!("Your account on {server} was approved. You can sign in now.")),
                Part::Button("Sign in", self.dashboard()),
            ];
            Letter::new("Your Hawk account is ready", parts, foot)
        } else {
            let text = format!("Whoever runs {server} didn't approve your account. What you entered is deleted.");
            Letter::new("Your Hawk account wasn't approved", vec![Part::Text(text)], foot)
        };
        self.send(to, &letter);
    }

    /// Tells the account holder that something about their sign-in changed,
    /// or of a sign-in from somewhere new, so one that isn't theirs doesn't
    /// go unnoticed. No links: a
    /// notice never asks the reader to act through it.
    pub fn send_notice(&self, to: &str, what: &str) {
        let parts = vec![
            Part::Text(what.to_owned()),
            Part::Facts(vec![("Account", to.to_owned()), ("Server", self.server().to_owned())]),
            Part::Text("If this was you, there's nothing to do.".to_owned()),
            Part::Text(
                "If it wasn't, sign in, check your sessions and second factors in Settings, and change your password. \
                 Or ask whoever runs the relay for help."
                    .to_owned(),
            ),
        ];
        let foot = "Hawk never puts a link in a security notice. Open the dashboard yourself.".to_owned();
        self.send(to, &Letter::new("Security notice for your Hawk account", parts, foot));
    }

    /// An alert about a machine. Waits for how it went, which the account can
    /// see.
    pub async fn send_alert(&self, to: &str, what: &str, at: &str) -> Result<(), String> {
        let facts = Part::Facts(vec![("When", at.to_owned()), ("Server", self.server().to_owned())]);
        let foot = "You asked for this in your Hawk account, under Alerts.".to_owned();
        let message = self.message(to, &Letter::new(what, vec![facts], foot))?;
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

    #[tokio::test]
    async fn a_message_has_both_and_a_notice_no_link() {
        let mailer = Mailer::that_keeps_them();
        mailer.send_notice("kim@example.com", "The password of your account was changed.");
        let (_, _, text) = mailer.sent.lock().unwrap().pop().unwrap();
        assert!(text.contains("Server: relay.example.com") && !text.contains("://"), "{text}");
        let letter = Letter::new("Title", vec![Part::Text("Text".into())], "Foot".into());
        let message = String::from_utf8(mailer.message("kim@example.com", &letter).unwrap().formatted()).unwrap();
        assert!(message.contains("multipart/alternative"));
        // The last is the one clients prefer.
        assert!(message.find("text/plain").unwrap() < message.find("text/html").unwrap());
    }

    #[test]
    fn resends_are_spaced_out() {
        let limiter = ResendLimiter::default();
        assert!(limiter.take(1));
        assert!(!limiter.take(1));
        assert!(limiter.take(2));
    }
}
