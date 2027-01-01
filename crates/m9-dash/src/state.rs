//! Shared Axum application state (`AppState`) and bounded in-memory brute-force rate limiter.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use crate::db::PgPool;

use crate::{config::AppConfig, crypto::CryptoService, mailer::Mailer};

const LOGIN_WINDOW: Duration = Duration::from_secs(15 * 60);
const MAX_LOGIN_FAILURES: usize = 10;
const MAX_TRACKED_KEYS: usize = 4096;

/// Bounded in-memory sliding-window brute-force guard for interactive login endpoints
/// (allows up to 10 failures per normalized identity within 15 minutes).
#[derive(Default)]
pub struct LoginRateLimiter {
    attempts: Mutex<HashMap<String, Vec<Instant>>>,
}

impl LoginRateLimiter {
    pub fn check_allowed(&self, key: &str) -> bool {
        let Ok(mut map) = self.attempts.lock() else {
            return true;
        };
        let norm = key.trim().to_ascii_lowercase();
        let now = Instant::now();
        if let Some(entries) = map.get_mut(&norm) {
            entries.retain(|t| now.duration_since(*t) < LOGIN_WINDOW);
            return entries.len() < MAX_LOGIN_FAILURES;
        }
        true
    }

    pub fn record_failure(&self, key: &str) {
        let Ok(mut map) = self.attempts.lock() else {
            return;
        };
        let now = Instant::now();
        if map.len() >= MAX_TRACKED_KEYS {
            map.retain(|_, v| {
                v.retain(|t| now.duration_since(*t) < LOGIN_WINDOW);
                !v.is_empty()
            });
        }
        let norm = key.trim().to_ascii_lowercase();
        let entries = map.entry(norm).or_default();
        entries.retain(|t| now.duration_since(*t) < LOGIN_WINDOW);
        entries.push(now);
    }

    pub fn clear(&self, key: &str) {
        if let Ok(mut map) = self.attempts.lock() {
            map.remove(&key.trim().to_ascii_lowercase());
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub config: Arc<AppConfig>,
    pub crypto: Arc<CryptoService>,
    pub http: reqwest::Client,
    pub mailer: Arc<Mailer>,
    pub metrics_cache: Arc<Mutex<Option<(Instant, String)>>>,
    pub login_limiter: Arc<LoginRateLimiter>,
}

impl AppState {
    pub fn new(db: PgPool, config: AppConfig) -> Result<Self, reqwest::Error> {
        let crypto = CryptoService::from_secret(&config.encryption_key);
        let http = reqwest::Client::builder()
            .user_agent(format!("m9-dash/{}", m9_shared::APP_VERSION))
            .build()?;
        let config_arc = Arc::new(config);
        let mailer = Arc::new(Mailer::new(Arc::clone(&config_arc), http.clone()));
        Ok(Self {
            db,
            config: config_arc,
            crypto: Arc::new(crypto),
            http,
            mailer,
            metrics_cache: Arc::new(Mutex::new(None)),
            login_limiter: Arc::new(LoginRateLimiter::default()),
        })
    }
}
