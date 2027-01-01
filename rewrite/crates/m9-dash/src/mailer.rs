//! Outbound HTML email delivery supporting SendGrid HTTP v3 and pure-Rust SMTP (`lettre`).

use std::sync::Arc;

use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor, message::header::ContentType,
    transport::smtp::authentication::Credentials,
};
use serde_json::json;

use crate::config::AppConfig;

/// Dual-transport email dispatcher (prefers SendGrid when `SENDGRID_API_KEY` is set, else SMTP).
#[derive(Clone)]
pub struct Mailer {
    config: Arc<AppConfig>,
    http: reqwest::Client,
}

impl Mailer {
    pub const fn new(config: Arc<AppConfig>, http: reqwest::Client) -> Self {
        Self { config, http }
    }

    pub fn is_configured(&self) -> bool {
        self.config.smtp_host.is_some() || self.config.sendgrid_api_key.is_some()
    }

    pub async fn send_html(&self, to: &str, subject: &str, html_body: &str) -> Result<(), String> {
        if let Some(api_key) = &self.config.sendgrid_api_key {
            let payload = json!({
                "personalizations": [{ "to": [{ "email": to }] }],
                "from": { "email": self.config.smtp_from },
                "subject": subject,
                "content": [{ "type": "text/html", "value": html_body }]
            });
            let resp = self
                .http
                .post("https://api.sendgrid.com/v3/mail/send")
                .bearer_auth(api_key)
                .json(&payload)
                .send()
                .await
                .map_err(|e| format!("sendgrid request error: {e}"))?;
            if !resp.status().is_success() {
                return Err(format!("sendgrid HTTP {}", resp.status()));
            }
            return Ok(());
        }

        if let Some(host) = &self.config.smtp_host {
            let from_addr = self
                .config
                .smtp_from
                .parse()
                .map_err(|e| format!("invalid SMTP_FROM: {e}"))?;
            let to_addr = to
                .parse()
                .map_err(|e| format!("invalid recipient {to}: {e}"))?;
            let email = Message::builder()
                .from(from_addr)
                .to(to_addr)
                .subject(subject)
                .header(ContentType::TEXT_HTML)
                .body(html_body.to_string())
                .map_err(|e| format!("mail build error: {e}"))?;

            let mut builder = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host)
                .port(self.config.smtp_port);
            if let (Some(u), Some(p)) = (&self.config.smtp_username, &self.config.smtp_password) {
                builder = builder.credentials(Credentials::new(u.clone(), p.clone()));
            }
            let mailer = builder.build();
            mailer
                .send(email)
                .await
                .map_err(|e| format!("smtp send error: {e}"))?;
            return Ok(());
        }

        tracing::info!(
            to,
            subject,
            "mailer not configured; skipping outbound email"
        );
        Ok(())
    }
}
