//! Outbound HTML email delivery supporting SendGrid HTTP v3 and our pure-Rust async SMTP client ([`crate::smtp`]).

use std::sync::Arc;

use serde_json::json;

use crate::{
    config::AppConfig,
    smtp::{SmtpMessage, send_html_email},
};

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
            send_html_email(&SmtpMessage {
                host,
                port: self.config.smtp_port,
                username: self.config.smtp_username.as_deref(),
                password: self.config.smtp_password.as_deref(),
                from: &self.config.smtp_from,
                to,
                subject,
                html_body,
            })
            .await?;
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
