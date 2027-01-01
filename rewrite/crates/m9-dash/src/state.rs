use std::{
    sync::{Arc, Mutex},
    time::Instant,
};

use sqlx::PgPool;

use crate::{config::AppConfig, crypto::CryptoService, mailer::Mailer};

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub config: Arc<AppConfig>,
    pub crypto: Arc<CryptoService>,
    pub http: reqwest::Client,
    pub mailer: Arc<Mailer>,
    pub metrics_cache: Arc<Mutex<Option<(Instant, String)>>>,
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
        })
    }
}
