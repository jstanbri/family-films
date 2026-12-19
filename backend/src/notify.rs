//! Emails the admin when someone new asks for access.
//!
//! Best effort by design: a mail problem is logged and never affects sign-in.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use lettre::{
    message::Mailbox, transport::smtp::authentication::Credentials, AsyncSmtpTransport,
    AsyncTransport, Message, Tokio1Executor,
};

/// Most emails sent per hour, so a flood of new Google accounts can't flood the inbox.
const MAX_PER_HOUR: u32 = 10;

pub struct Notifier {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
    to: Mailbox,
    admin_url: String,
    window: Mutex<(Instant, u32)>,
}

impl Notifier {
    /// `None` (with a log line saying why) unless SMTP_USERNAME and SMTP_PASSWORD are set.
    pub fn from_env(public_origin: &str, admin_email: &str) -> Option<Arc<Self>> {
        let var = |name: &str| std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let (Some(user), Some(pass)) = (var("SMTP_USERNAME"), var("SMTP_PASSWORD")) else {
            tracing::warn!("Email alerts are off: set SMTP_USERNAME and SMTP_PASSWORD to be told about new sign-ins");
            return None;
        };
        let host = var("SMTP_HOST").unwrap_or_else(|| "smtp.gmail.com".into());
        let parse = |what: &str, v: &str| -> Option<Mailbox> {
            v.parse().map_err(|e| tracing::error!("Email alerts are off: bad {what} address: {e}")).ok()
        };
        let from = parse("SMTP_FROM", &var("SMTP_FROM").unwrap_or_else(|| user.clone()))?;
        let to = parse("NOTIFY_EMAIL", &var("NOTIFY_EMAIL").unwrap_or_else(|| admin_email.to_string()))?;

        // Credentials only ever travel over TLS. Plain SMTP exists for local tests only
        // and is not compiled into release builds.
        #[allow(unused_mut)]
        let mut builder = AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&host)
            .map_err(|e| tracing::error!("Email alerts are off: {e}"))
            .ok()?;
        #[cfg(debug_assertions)]
        if var("SMTP_SECURITY").as_deref() == Some("none") {
            builder = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&host);
        }
        if let Some(port) = var("SMTP_PORT").and_then(|p| p.parse::<u16>().ok()) {
            builder = builder.port(port);
        }
        let transport = builder
            .credentials(Credentials::new(user, pass))
            .timeout(Some(Duration::from_secs(15)))
            .build();

        tracing::info!("Email alerts on: new sign-ins will be sent to {}", to.email);
        Some(Arc::new(Self {
            transport,
            from,
            to,
            admin_url: format!("{public_origin}/admin"),
            window: Mutex::new((Instant::now(), 0)),
        }))
    }

    /// Tell the admin someone is waiting. Returns immediately; sending happens in the background.
    pub fn new_signup(self: &Arc<Self>, name: &str, email: &str) {
        if !self.within_limit() {
            tracing::warn!("Email alert skipped: {MAX_PER_HOUR} per hour limit reached");
            return;
        }
        let body = format!(
            "{} ({}) has signed in to Family Films for the first time and is waiting for your approval.\n\n\
             Approve or reject them here:\n{}\n",
            plain(name), plain(email), self.admin_url
        );
        let message = Message::builder()
            .from(self.from.clone())
            .to(self.to.clone())
            .subject("Family Films: someone is waiting for approval")
            .body(body);
        let this = self.clone();
        tokio::spawn(async move {
            match message {
                Ok(m) => match this.transport.send(m).await {
                    Ok(_) => tracing::info!("Sent approval alert for a new sign-in"),
                    Err(e) => tracing::error!("Could not send approval alert: {e}"),
                },
                Err(e) => tracing::error!("Could not build approval alert: {e}"),
            }
        });
    }

    fn within_limit(&self) -> bool {
        let mut w = self.window.lock().unwrap();
        if w.0.elapsed() > Duration::from_secs(3600) {
            *w = (Instant::now(), 0);
        }
        w.1 += 1;
        w.1 <= MAX_PER_HOUR
    }
}

/// Names come from Google accounts; keep them to one printable line.
fn plain(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(120).collect()
}

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn names_cannot_break_out_of_their_line() {
        assert_eq!(plain("Eve\r\nBcc: x@y.z"), "EveBcc: x@y.z");
        assert_eq!(plain(&"a".repeat(500)).len(), 120);
    }
}
