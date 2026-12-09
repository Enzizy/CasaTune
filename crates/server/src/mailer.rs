//! Outgoing email (session invites) over SMTP.
//!
//! Optional: without SMTP_URL the server sends nothing and the app hides the
//! email-invite fields, leaving copy-the-link as the way to invite people.
//!
//!   SMTP_URL=smtps://user:app-password@smtp.gmail.com:465
//!   SMTP_FROM=CasaTune <studio@yourcompany.com>
//!
//! (`smtp://…:587?tls=required` for STARTTLS servers.)

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
    message::{Mailbox, MultiPart, SinglePart, header::ContentType},
};

pub struct Mailer {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
}

/// A calendar invite to attach: the scheduled session as one event.
pub struct CalendarEvent<'a> {
    pub uid: &'a str,
    pub title: &'a str,
    pub description: &'a str,
    pub link: &'a str,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub organizer_name: &'a str,
    pub organizer_email: &'a str,
}

impl Mailer {
    pub fn from_env() -> Result<Option<Self>> {
        let Some(url) = std::env::var("SMTP_URL")
            .ok()
            .filter(|v| !v.trim().is_empty())
        else {
            return Ok(None);
        };
        let from = std::env::var("SMTP_FROM")
            .context("SMTP_FROM is required with SMTP_URL, e.g. \"CasaTune <studio@example.com>\"")?
            .parse::<Mailbox>()
            .context("SMTP_FROM isn't a valid address")?;
        let transport = AsyncSmtpTransport::<Tokio1Executor>::from_url(url.trim())
            .context("SMTP_URL isn't a valid smtp:// or smtps:// URL")?
            .build();
        Ok(Some(Self { transport, from }))
    }

    pub async fn send(
        &self,
        to: &str,
        subject: &str,
        text: &str,
        event: Option<&CalendarEvent<'_>>,
    ) -> Result<()> {
        let to: Mailbox = to.parse().context("invalid recipient address")?;
        let builder = Message::builder()
            .from(self.from.clone())
            .to(to.clone())
            .subject(subject);
        let message = match event {
            None => builder
                .header(ContentType::TEXT_PLAIN)
                .body(text.to_string())?,
            Some(event) => {
                let ics = ics(event, to.email.as_ref());
                let calendar = ContentType::parse("text/calendar; charset=utf-8; method=REQUEST")?;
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

/// Minimal iCalendar invite (RFC 5545): one event with the join link.
fn ics(e: &CalendarEvent<'_>, attendee: &str) -> String {
    let stamp = |t: DateTime<Utc>| t.format("%Y%m%dT%H%M%SZ").to_string();
    let description = format!("{}\n\nJoin: {}", e.description, e.link);
    let lines = [
        "BEGIN:VCALENDAR".to_string(),
        "VERSION:2.0".into(),
        "PRODID:-//CasaTune//Studio//EN".into(),
        "METHOD:REQUEST".into(),
        "BEGIN:VEVENT".into(),
        format!("UID:{}@casatune", e.uid),
        format!("DTSTAMP:{}", stamp(Utc::now())),
        format!("DTSTART:{}", stamp(e.start)),
        format!("DTEND:{}", stamp(e.end)),
        format!("SUMMARY:{}", escape(e.title)),
        format!("DESCRIPTION:{}", escape(&description)),
        format!("LOCATION:{}", escape(e.link)),
        format!("URL:{}", e.link),
        format!(
            "ORGANIZER;CN={}:mailto:{}",
            param(e.organizer_name),
            e.organizer_email
        ),
        format!("ATTENDEE;ROLE=REQ-PARTICIPANT;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:{attendee}"),
        "END:VEVENT".into(),
        "END:VCALENDAR".into(),
    ];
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

    #[test]
    fn invite_is_folded_and_escaped() {
        let start = "2026-12-10T09:00:00Z".parse().unwrap();
        let end = "2026-12-10T10:00:00Z".parse().unwrap();
        let text = ics(
            &CalendarEvent {
                uid: "abc",
                title: "Ep. 12; guests, intro",
                description: "A long description that goes on and on so the line has to be folded somewhere",
                link: "https://studio.example.com/kpz-wqhm-tra",
                start,
                end,
                organizer_name: "Alex \"Host\"",
                organizer_email: "alex@example.com",
            },
            "guest@example.com",
        );
        assert!(text.contains("SUMMARY:Ep. 12\\; guests\\, intro"));
        assert!(text.contains("DTSTART:20261210T090000Z"));
        assert!(text.contains("ORGANIZER;CN=\"Alex Host\":mailto:alex@example.com"));
        assert!(text.lines().all(|l| l.len() <= 75));
        assert!(text.contains("\r\n "), "long description should be folded");
    }
}
