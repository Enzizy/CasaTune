//! Outgoing email: session invites and "Invite by email".
//!
//! Optional, and one of two ways. Without either, the app hides the email
//! fields and people share the link.
//!
//! Google Apps Script (deploy/apps-script): a small web app in a Google
//! account sends the email and puts scheduled sessions on that account's
//! Google Calendar with the invitees as guests. No mail password here.
//!
//! ```text
//! APPS_SCRIPT_URL=https://script.google.com/macros/s/…/exec
//! APPS_SCRIPT_SECRET=<the same random string as in the script's properties>
//! ```
//!
//! SMTP: plain email with a calendar invite (.ics) attached.
//!
//! ```text
//! SMTP_URL=smtps://user:app-password@smtp.gmail.com:465
//! SMTP_FROM=CasaTune <studio@yourcompany.com>
//! ```

use std::time::Duration;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
    message::{Mailbox, MultiPart, SinglePart, header::ContentType},
};
use serde_json::{Value, json};

pub enum Mailer {
    AppsScript(AppsScript),
    Smtp(Smtp),
}

pub struct AppsScript {
    http: reqwest::Client,
    url: String,
    secret: String,
}

pub struct Smtp {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
}

/// A scheduled session, as an invite.
pub struct Invite {
    /// The space id: stable, so a cancellation matches its invite.
    pub uid: String,
    pub title: String,
    pub about: String,
    pub link: String,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub host_name: String,
    pub host_email: String,
}

impl Invite {
    pub fn subject(&self) -> String {
        format!(
            "{} invited you to \u{201c}{}\u{201d}",
            self.host_name, self.title
        )
    }

    /// Body of the invite email (SMTP), or the calendar event's description.
    fn text(&self, for_calendar: bool) -> String {
        let when = if for_calendar {
            String::new()
        } else {
            format!(
                "When: {} (the attached calendar invite shows your local time)\n",
                self.start.format("%A %-d %B %Y, %H:%M UTC")
            )
        };
        let about = if self.about.is_empty() {
            String::new()
        } else {
            format!("{}\n\n", self.about)
        };
        format!(
            "{host} invited you to record \u{201c}{title}\u{201d} on CasaTune.\n\n\
             {when}Join: {link}\n\n{about}\
             No account needed: open the link at the time, allow your camera and microphone, \
             and type your name.\n",
            host = self.host_name,
            title = self.title,
            link = self.link,
        )
    }
}

impl Mailer {
    /// Apps Script if configured, else SMTP, else none.
    pub fn from_env() -> Result<Option<Self>> {
        let var = |name: &str| {
            std::env::var(name)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        if let Some(url) = var("APPS_SCRIPT_URL") {
            if !url.starts_with("https://script.google.com/") || !url.ends_with("/exec") {
                bail!(
                    "APPS_SCRIPT_URL should be the web app address ending in /exec, \
                     e.g. https://script.google.com/macros/s/…/exec"
                );
            }
            let secret = var("APPS_SCRIPT_SECRET")
                .context("APPS_SCRIPT_SECRET is required with APPS_SCRIPT_URL")?;
            if secret.len() < 24 {
                bail!("APPS_SCRIPT_SECRET should be at least 24 characters");
            }
            if var("SMTP_URL").is_some() {
                tracing::warn!("both APPS_SCRIPT_URL and SMTP_URL are set; using Apps Script");
            }
            let http = reqwest::Client::builder()
                .timeout(APPS_SCRIPT_ATTEMPT_TIMEOUT)
                .build()
                .context("building HTTP client")?;
            return Ok(Some(Self::AppsScript(AppsScript { http, url, secret })));
        }
        let Some(url) = var("SMTP_URL") else {
            return Ok(None);
        };
        let from = var("SMTP_FROM")
            .context("SMTP_FROM is required with SMTP_URL, e.g. \"CasaTune <studio@example.com>\"")?
            .parse::<Mailbox>()
            .context("SMTP_FROM isn't a valid address")?;
        let transport = AsyncSmtpTransport::<Tokio1Executor>::from_url(&url)
            .context("SMTP_URL isn't a valid smtp:// or smtps:// URL")?
            .build();
        Ok(Some(Self::Smtp(Smtp { transport, from })))
    }

    /// Log at startup whether email works, so a setup mistake shows in the logs.
    pub async fn check(&self) {
        match self {
            Self::AppsScript(a) => match a.call(json!({ "action": "ping" })).await {
                Ok(v) => tracing::info!(
                    emails_left_today = %v["quota"],
                    cancel_notices = %v["cancelNotices"],
                    "email via Apps Script is working"
                ),
                Err(e) => {
                    tracing::warn!(error = %format!("{e:#}"), "email via Apps Script isn't working")
                }
            },
            Self::Smtp(s) => match s.transport.test_connection().await {
                Ok(true) => tracing::info!("email via SMTP is working"),
                Ok(false) => tracing::warn!("email via SMTP: the server didn't answer"),
                Err(e) => tracing::warn!(error = %e, "email via SMTP isn't working"),
            },
        }
    }

    /// Emails the account may still send today; `None` when there's no telling
    /// (SMTP, or Google didn't answer).
    pub async fn left_today(&self) -> Option<i64> {
        match self {
            Self::AppsScript(a) => a.call(json!({ "action": "ping" })).await.ok()?["quota"].as_i64(),
            Self::Smtp(_) => None,
        }
    }

    /// A plain email (the in-call "Invite by email"). Replies go to `reply_to`.
    pub async fn send(
        &self,
        to: &str,
        subject: &str,
        text: &str,
        reply_to: Option<&str>,
    ) -> Result<()> {
        match self {
            Self::AppsScript(a) => {
                a.call(json!({
                    "action": "email", "to": to, "subject": subject, "text": text, "replyTo": reply_to,
                }))
                .await?;
                Ok(())
            }
            Self::Smtp(s) => s.send(to, subject, text, reply_to, None).await,
        }
    }

    /// Invite people to a scheduled session. With Apps Script it becomes a
    /// Google Calendar event (the host is a guest too) and its id is returned,
    /// to cancel it later.
    pub async fn invite(&self, invite: &Invite, guests: &[String]) -> Result<Option<String>> {
        match self {
            Self::AppsScript(a) => {
                let mut all = guests.to_vec();
                if !all
                    .iter()
                    .any(|g| g.eq_ignore_ascii_case(&invite.host_email))
                {
                    all.push(invite.host_email.clone());
                }
                let v = a
                    .call(json!({
                        "action": "createEvent",
                        "title": invite.title,
                        "description": invite.text(true),
                        "link": invite.link,
                        "start": invite.start.to_rfc3339(),
                        "end": invite.end.to_rfc3339(),
                        "guests": all,
                    }))
                    .await?;
                Ok(v["eventId"].as_str().map(str::to_string))
            }
            Self::Smtp(s) => {
                let (subject, text) = (invite.subject(), invite.text(false));
                let mut failed = 0;
                for to in guests {
                    let ics = ics(invite, to, Method::Request);
                    if let Err(e) = s
                        .send(
                            to,
                            &subject,
                            &text,
                            Some(&invite.host_email),
                            Some((ics, Method::Request)),
                        )
                        .await
                    {
                        failed += 1;
                        tracing::warn!(space = %invite.uid, error = %format!("{e:#}"), "invite email failed");
                    }
                }
                if failed == guests.len() && !guests.is_empty() {
                    bail!("no invite could be sent");
                }
                Ok(None)
            }
        }
    }

    /// Tell the invitees a scheduled session is off.
    pub async fn cancel(
        &self,
        invite: &Invite,
        calendar_event_id: Option<&str>,
        guests: &[String],
    ) -> Result<()> {
        match self {
            Self::AppsScript(a) => {
                // No event means the invite never went out (or went by SMTP before).
                if let Some(id) = calendar_event_id {
                    a.call(json!({ "action": "cancelEvent", "eventId": id }))
                        .await?;
                }
                Ok(())
            }
            Self::Smtp(s) => {
                let subject = format!("Cancelled: \u{201c}{}\u{201d}", invite.title);
                let text = format!(
                    "{} cancelled \u{201c}{}\u{201d}, planned for {}.\n",
                    invite.host_name,
                    invite.title,
                    invite.start.format("%A %-d %B %Y, %H:%M UTC")
                );
                for to in guests {
                    let ics = ics(invite, to, Method::Cancel);
                    if let Err(e) = s
                        .send(
                            to,
                            &subject,
                            &text,
                            Some(&invite.host_email),
                            Some((ics, Method::Cancel)),
                        )
                        .await
                    {
                        tracing::warn!(space = %invite.uid, error = %format!("{e:#}"), "cancel email failed");
                    }
                }
                Ok(())
            }
        }
    }
}

/// Tries per call. From a server, Google never answers about half of the
/// requests (measured: they hang 5 minutes or fail after 2) and answers the
/// rest in 1.5-4 s, sometimes several stalls in a row. So: short tries, many.
const APPS_SCRIPT_ATTEMPTS: u32 = 12;
const APPS_SCRIPT_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(10);

impl AppsScript {
    /// POST to the web app, retrying stalls. Every try carries the same
    /// requestId, so the script runs the request once even if a stalled try
    /// did get through. Google answers with a redirect to the result, which
    /// reqwest follows (as a GET, as Google expects).
    async fn call(&self, mut body: Value) -> Result<Value> {
        body["secret"] = json!(self.secret);
        body["requestId"] = json!(crate::crypto::random_token());
        let mut last = None;
        for attempt in 1..=APPS_SCRIPT_ATTEMPTS {
            if attempt > 1 {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            match self.try_once(&body).await {
                Ok(v) => return Ok(v),
                Err(Attempt::Retry(e)) => {
                    tracing::info!(attempt, error = %format!("{e:#}"), "Apps Script didn't answer, retrying");
                    last = Some(e);
                }
                Err(Attempt::Fail(e)) => return Err(e),
            }
        }
        Err(last
            .unwrap_or_else(|| anyhow::anyhow!("no attempt made"))
            .context(format!(
                "Apps Script didn't answer after {APPS_SCRIPT_ATTEMPTS} tries"
            )))
    }

    async fn try_once(&self, body: &Value) -> std::result::Result<Value, Attempt> {
        let res = self
            .http
            .post(&self.url)
            .json(body)
            .send()
            .await
            .map_err(|e| {
                Attempt::Retry(
                    anyhow::Error::new(e.without_url())
                        .context("couldn't reach the Apps Script web app"),
                )
            })?;
        let status = res.status();
        let text = res.text().await.map_err(|e| {
            Attempt::Retry(
                anyhow::Error::new(e.without_url()).context("reading the Apps Script answer"),
            )
        })?;
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            let e = anyhow::anyhow!(
                "the Apps Script web app answered {status} with something other than its JSON.                  Is it deployed with \"Who has access: Anyone\", and is APPS_SCRIPT_URL the /exec address?"
            );
            return Err(if status.is_server_error() {
                Attempt::Retry(e)
            } else {
                Attempt::Fail(e)
            });
        };
        if v["ok"] == json!(true) {
            return Ok(v);
        }
        let error = v["error"].as_str().unwrap_or("unknown error");
        let e = anyhow::anyhow!("Apps Script: {error}");
        // The script is still busy with a stalled try of this same request.
        Err(if error.starts_with("busy") {
            Attempt::Retry(e)
        } else {
            Attempt::Fail(e)
        })
    }
}

enum Attempt {
    Retry(anyhow::Error),
    Fail(anyhow::Error),
}

impl Smtp {
    async fn send(
        &self,
        to: &str,
        subject: &str,
        text: &str,
        reply_to: Option<&str>,
        calendar: Option<(String, Method)>,
    ) -> Result<()> {
        let to: Mailbox = to.parse().context("invalid recipient address")?;
        let mut builder = Message::builder()
            .from(self.from.clone())
            .to(to)
            .subject(subject);
        if let Some(reply_to) = reply_to.and_then(|r| r.parse::<Mailbox>().ok()) {
            builder = builder.reply_to(reply_to);
        }
        let message = match calendar {
            None => builder
                .header(ContentType::TEXT_PLAIN)
                .body(text.to_string())?,
            Some((ics, method)) => {
                let calendar = ContentType::parse(&format!(
                    "text/calendar; charset=utf-8; method={}",
                    method.as_str()
                ))?;
                builder.multipart(
                    MultiPart::mixed()
                        .multipart(
                            MultiPart::alternative()
                                .singlepart(SinglePart::plain(text.to_string()))
                                .singlepart(
                                    SinglePart::builder()
                                        .header(calendar.clone())
                                        .body(ics.clone()),
                                ),
                        )
                        .singlepart(
                            lettre::message::Attachment::new("invite.ics".into())
                                .body(ics, calendar),
                        ),
                )?
            }
        };
        self.transport
            .send(message)
            .await
            .context("sending email")?;
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Method {
    Request,
    Cancel,
}

impl Method {
    fn as_str(self) -> &'static str {
        match self {
            Method::Request => "REQUEST",
            Method::Cancel => "CANCEL",
        }
    }
}

/// Minimal iCalendar invite (RFC 5545): one event with the join link.
fn ics(e: &Invite, attendee: &str, method: Method) -> String {
    let stamp = |t: DateTime<Utc>| t.format("%Y%m%dT%H%M%SZ").to_string();
    let description = e.text(true);
    let mut lines = vec![
        "BEGIN:VCALENDAR".to_string(),
        "VERSION:2.0".into(),
        "PRODID:-//CasaTune//Studio//EN".into(),
        format!("METHOD:{}", method.as_str()),
        "BEGIN:VEVENT".into(),
        format!("UID:{}@casatune", e.uid),
        format!("DTSTAMP:{}", stamp(Utc::now())),
        format!("DTSTART:{}", stamp(e.start)),
        format!("DTEND:{}", stamp(e.end)),
        format!("SUMMARY:{}", escape(&e.title)),
        format!("DESCRIPTION:{}", escape(&description)),
        format!("LOCATION:{}", escape(&e.link)),
        format!("URL:{}", e.link),
        format!(
            "ORGANIZER;CN={}:mailto:{}",
            param(&e.host_name),
            e.host_email
        ),
        format!("ATTENDEE;ROLE=REQ-PARTICIPANT;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:{attendee}"),
    ];
    if let Method::Cancel = method {
        lines.push("STATUS:CANCELLED".into());
        lines.push("SEQUENCE:1".into());
    }
    lines.push("END:VEVENT".into());
    lines.push("END:VCALENDAR".into());
    lines
        .iter()
        .map(|l| fold(l))
        .collect::<Vec<_>>()
        .join("\r\n")
        + "\r\n"
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace(';', "\\;")
        .replace(',', "\\,")
        .replace("\r\n", "\\n")
        .replace('\n', "\\n")
}

/// A parameter value (the organizer's name): quoted, without characters that end it.
fn param(text: &str) -> String {
    format!("\"{}\"", text.replace(['"', '\r', '\n'], ""))
}

/// Lines longer than 75 bytes continue on the next line after a space.
fn fold(line: &str) -> String {
    let mut out = String::new();
    let mut width = 0;
    for c in line.chars() {
        if width + c.len_utf8() > 75 {
            out.push_str("\r\n ");
            width = 1;
        }
        out.push(c);
        width += c.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Invite {
        Invite {
            uid: "abc".into(),
            title: "Ep. 12; guests, intro".into(),
            about: "A long description that goes on and on so the line has to be folded somewhere"
                .into(),
            link: "https://studio.example.com/kpz-wqhm-tra".into(),
            start: "2026-12-10T09:00:00Z".parse().unwrap(),
            end: "2026-12-10T10:00:00Z".parse().unwrap(),
            host_name: "Alex \"Host\"".into(),
            host_email: "alex@example.com".into(),
        }
    }

    #[test]
    fn invite_is_folded_and_escaped() {
        let text = ics(&sample(), "guest@example.com", Method::Request);
        assert!(text.contains("METHOD:REQUEST"));
        assert!(text.contains("SUMMARY:Ep. 12\\; guests\\, intro"));
        assert!(text.contains("DTSTART:20261210T090000Z"));
        assert!(text.contains("ORGANIZER;CN=\"Alex Host\":mailto:alex@example.com"));
        assert!(text.lines().all(|l| l.len() <= 75));
        assert!(text.contains("\r\n "), "long description should be folded");
        assert!(!text.contains("STATUS:CANCELLED"));
    }

    #[test]
    fn cancellation_matches_the_invite() {
        let text = ics(&sample(), "guest@example.com", Method::Cancel);
        assert!(text.contains("METHOD:CANCEL"));
        assert!(text.contains("UID:abc@casatune"));
        assert!(text.contains("STATUS:CANCELLED"));
    }

    /// A stand-in for Google: POST answers 302 to a result URL, which must be
    /// fetched with GET, like script.google.com does.
    #[tokio::test]
    async fn apps_script_follows_googles_redirect() {
        use axum::{
            Json, Router,
            http::StatusCode,
            response::Redirect,
            routing::{get, post},
        };
        use std::sync::{Arc, Mutex};

        let seen: Arc<Mutex<Option<Value>>> = Arc::default();
        let store = seen.clone();
        let app = Router::new()
            .route(
                "/macros/s/x/exec",
                post(move |Json(body): Json<Value>| async move {
                    let ok = body["secret"] == "s".repeat(24);
                    *store.lock().unwrap() = Some(body);
                    if ok {
                        Redirect::to("/echo?ok=1")
                    } else {
                        Redirect::to("/echo?ok=0")
                    }
                }),
            )
            .route(
                "/echo",
                get(|q: axum::extract::RawQuery| async move {
                    if q.0.as_deref() == Some("ok=1") {
                        (
                            StatusCode::OK,
                            Json(json!({ "ok": true, "eventId": "ev1@google.com" })),
                        )
                    } else {
                        (
                            StatusCode::OK,
                            Json(json!({ "ok": false, "error": "unauthorized" })),
                        )
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let script = |secret: &str| AppsScript {
            http: reqwest::Client::new(),
            url: format!("http://{addr}/macros/s/x/exec"),
            secret: secret.into(),
        };
        let mailer = Mailer::AppsScript(script(&"s".repeat(24)));
        let id = mailer
            .invite(&sample(), &["guest@example.com".into()])
            .await
            .unwrap();
        assert_eq!(id.as_deref(), Some("ev1@google.com"));
        let body = seen.lock().unwrap().take().unwrap();
        assert_eq!(body["action"], "createEvent");
        assert_eq!(
            body["guests"],
            json!(["guest@example.com", "alex@example.com"])
        );
        assert!(
            body["description"]
                .as_str()
                .unwrap()
                .contains("Join: https://studio.example.com/kpz-wqhm-tra")
        );

        let wrong = Mailer::AppsScript(script(&"x".repeat(24)));
        let err = wrong.send("a@b.test", "s", "t", None).await.unwrap_err();
        assert!(format!("{err:#}").contains("unauthorized"));
    }

    /// Google sometimes stalls a request: the next try goes out with the
    /// same requestId, so the script can tell it's a repeat.
    #[tokio::test]
    async fn apps_script_retries_a_stalled_request() {
        use axum::{Json, Router, routing::post};
        use std::sync::{Arc, Mutex};

        let ids: Arc<Mutex<Vec<String>>> = Arc::default();
        let seen = ids.clone();
        let app = Router::new().route(
            "/exec",
            post(move |Json(body): Json<Value>| async move {
                let first = {
                    let mut ids = seen.lock().unwrap();
                    ids.push(body["requestId"].as_str().unwrap().to_string());
                    ids.len() == 1
                };
                if first {
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
                Json(json!({ "ok": true }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let mailer = Mailer::AppsScript(AppsScript {
            http: reqwest::Client::builder()
                .timeout(Duration::from_millis(500))
                .build()
                .unwrap(),
            url: format!("http://{addr}/exec"),
            secret: "s".repeat(24),
        });
        mailer.send("a@b.test", "s", "t", None).await.unwrap();
        let ids = ids.lock().unwrap();
        assert_eq!(ids.len(), 2);
        assert_eq!(ids[0], ids[1]);
    }
}
