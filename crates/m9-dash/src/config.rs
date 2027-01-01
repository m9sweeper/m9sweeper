//! Environment-driven runtime configuration for `m9-dash` (Full control plane or Falco Bulkhead mode).

use std::env;

/// Operating mode selected via `M9_SERVER_MODE` / `SERVER_MODE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerMode {
    /// Complete control plane: UI, docs, auth, cluster/scanning APIs, admission webhook, and Falco.
    Full,
    /// Isolated Falco bulkhead: exposes only `/api/health`, `/api/info`, `/api/v1/metrics`, and `/api/falco/*`.
    FalcoOnly,
}

/// Fail-closed (`Deny`) vs fail-open (`Allow`) fallback when the admission webhook cannot look up a cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionDefaultAction {
    Deny,
    Allow,
}

/// Parsed server configuration populated once at startup via [`AppConfig::from_env`].
#[derive(Debug, Clone)]
pub struct AppConfig {
    pub host: String,
    pub port: u16,
    pub tls_port: u16,
    pub tls_cert_path: Option<String>,
    pub tls_key_path: Option<String>,
    pub base_url: String,
    pub database_url: String,
    pub db_max_connections: u32,
    pub encryption_key: String,
    pub server_mode: ServerMode,
    pub admission_default_action: AdmissionDefaultAction,
    pub cron_enabled: bool,
    pub metrics_token: Option<String>,
    pub file_storage_dir: String,
    pub session_ttl_hours: i64,
    pub smtp_host: Option<String>,
    pub smtp_port: u16,
    pub smtp_username: Option<String>,
    pub smtp_password: Option<String>,
    pub smtp_from: String,
    pub sendgrid_api_key: Option<String>,
}

impl AppConfig {
    pub fn from_env() -> Self {
        let host = env::var("SERVER_HOST").unwrap_or_else(|_| "0.0.0.0".to_string());
        let port = env::var("SERVER_PORT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(3000);
        let tls_port = env::var("TLS_PORT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(8443);
        let tls_cert_path = env::var("TLS_CERT_PATH").ok().filter(|v| !v.is_empty());
        let tls_key_path = env::var("TLS_KEY_PATH").ok().filter(|v| !v.is_empty());
        let base_url =
            env::var("SERVER_BASE_URL").unwrap_or_else(|_| format!("http://localhost:{port}"));
        let database_url = env::var("DATABASE_URL").unwrap_or_else(|_| {
            let db_host =
                env::var("DATABASE_CONNECTION_HOST").unwrap_or_else(|_| "localhost".to_string());
            let db_port =
                env::var("DATABASE_CONNECTION_PORT").unwrap_or_else(|_| "5432".to_string());
            let db_name = env::var("DATABASE_CONNECTION_DATABASE")
                .unwrap_or_else(|_| "m9sweeper".to_string());
            let db_user = env::var("DATABASE_CONNECTION_USERNAME")
                .unwrap_or_else(|_| "m9sweeper".to_string());
            let db_pass = env::var("DATABASE_CONNECTION_PASSWORD")
                .unwrap_or_else(|_| "m9sweeper_dev_password".to_string());
            format!("postgres://{db_user}:{db_pass}@{db_host}:{db_port}/{db_name}")
        });
        let db_max_connections = env::var("DATABASE_POOL_MAX")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(15);
        let encryption_key = env::var("M9_ENCRYPTION_KEY")
            .unwrap_or_else(|_| "dev-only-insecure-key-replace-in-production-32b".to_string());
        let server_mode = match env::var("M9_SERVER_MODE")
            .or_else(|_| env::var("SERVER_MODE"))
            .as_deref()
        {
            Ok("falco-only" | "FALCO_ONLY") => ServerMode::FalcoOnly,
            _ => ServerMode::Full,
        };
        let admission_default_action =
            match env::var("ADMISSION_CONTROLLER_DEFAULT_ACTION").as_deref() {
                Ok("allow" | "ALLOW") => AdmissionDefaultAction::Allow,
                _ => AdmissionDefaultAction::Deny,
            };
        let cron_enabled = env::var("M9_CRON_ENABLED")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(true);
        let metrics_token = env::var("M9_METRICS_TOKEN").ok().filter(|v| !v.is_empty());
        let file_storage_dir = env::var("FILE_MANAGEMENT_LOCAL_DEST")
            .unwrap_or_else(|_| "/tmp/m9sweeper-files".into());
        let session_ttl_hours = env::var("M9_SESSION_TTL_HOURS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(8);
        let smtp_host = env::var("SMTP_HOST").ok().filter(|v| !v.is_empty());
        let smtp_port = env::var("SMTP_PORT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(587);
        let smtp_username = env::var("SMTP_USERNAME").ok().filter(|v| !v.is_empty());
        let smtp_password = env::var("SMTP_PASSWORD").ok().filter(|v| !v.is_empty());
        let smtp_from =
            env::var("SMTP_FROM").unwrap_or_else(|_| "noreply@m9sweeper.local".to_string());
        let sendgrid_api_key = env::var("SENDGRID_API_KEY").ok().filter(|v| !v.is_empty());

        Self {
            host,
            port,
            tls_port,
            tls_cert_path,
            tls_key_path,
            base_url,
            database_url,
            db_max_connections,
            encryption_key,
            server_mode,
            admission_default_action,
            cron_enabled,
            metrics_token,
            file_storage_dir,
            session_ttl_hours,
            smtp_host,
            smtp_port,
            smtp_username,
            smtp_password,
            smtp_from,
            sendgrid_api_key,
        }
    }
}
