//! Native pure-Rust TLS (`rustls` + `ring`) helpers for:
//! - HTTPS listener serving Kubernetes `ValidatingWebhookConfiguration` (`serve_tls`)
//! - Outbound TLS client configuration (`build_client_config`) used by pure-Rust SMTP (`STARTTLS`/SMTPS)
//!   and pure-Rust LDAPv3 (`ldaps://`) without `rustls-pemfile` or `rustls-native-certs`.

use std::{net::SocketAddr, path::Path, sync::Arc};

use axum::Router;
use hyper_util::{
    rt::{TokioExecutor, TokioIo},
    server::conn::auto::Builder,
    service::TowerToHyperService,
};
use tokio::net::TcpListener;
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        ClientConfig, RootCertStore, ServerConfig,
        pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    },
};

/// Loads PEM root CA certificates from `SSL_CERT_FILE` or standard system CA bundles
/// (`/etc/ssl/certs/ca-certificates.crt`, `/etc/ssl/cert.pem`) into a [`RootCertStore`].
pub fn load_system_root_store() -> RootCertStore {
    let mut roots = RootCertStore::empty();
    let mut candidates: Vec<String> = Vec::new();
    if let Ok(custom) = std::env::var("SSL_CERT_FILE")
        && !custom.trim().is_empty()
    {
        candidates.push(custom);
    }
    candidates.push("/etc/ssl/certs/ca-certificates.crt".to_string());
    candidates.push("/etc/ssl/cert.pem".to_string());
    candidates.push("/etc/pki/tls/certs/ca-bundle.crt".to_string());

    for path in candidates {
        if !Path::new(&path).exists() {
            continue;
        }
        if let Ok(iter) = CertificateDer::pem_file_iter(&path) {
            for cert in iter.flatten() {
                let _ = roots.add(cert);
            }
            if !roots.is_empty() {
                break;
            }
        }
    }
    roots
}

/// Builds a pure-Rust `rustls` [`ClientConfig`] backed by `ring` and system/container root CAs.
pub fn build_client_config() -> Result<Arc<ClientConfig>, String> {
    let roots = load_system_root_store();
    #[allow(deprecated)]
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    let cfg = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("TLS protocol config error: {e}"))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(cfg))
}

/// Starts the native `tokio-rustls` HTTPS listener serving `router` on `addr`.
pub async fn serve_tls(
    addr: SocketAddr,
    cert_path: &str,
    key_path: &str,
    router: Router,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let certs: Vec<CertificateDer<'static>> =
        CertificateDer::pem_file_iter(cert_path)?.collect::<Result<Vec<_>, _>>()?;
    if certs.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "TLS certificate file contains no certificates",
        )
        .into());
    }

    let key = PrivateKeyDer::from_pem_file(key_path)?;

    #[allow(deprecated)]
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    let mut tls_cfg = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(certs, key)?;
    tls_cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];

    let acceptor = TlsAcceptor::from(Arc::new(tls_cfg));
    let listener = TcpListener::bind(addr).await?;
    tracing::info!(%addr, cert_path, "started native Rustls HTTPS webhook listener");

    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(v) => v,
            Err(err) => {
                tracing::warn!(error = %err, "TLS accept error");
                continue;
            }
        };
        let acceptor = acceptor.clone();
        let app = router.clone();
        tokio::spawn(async move {
            let tls_stream = match acceptor.accept(stream).await {
                Ok(s) => s,
                Err(err) => {
                    tracing::debug!(%peer, error = %err, "TLS handshake failed");
                    return;
                }
            };
            let io = TokioIo::new(tls_stream);
            let service = TowerToHyperService::new(app);
            if let Err(err) = Builder::new(TokioExecutor::new())
                .serve_connection(io, service)
                .await
            {
                tracing::debug!(%peer, error = %err, "HTTPS connection error");
            }
        });
    }
}
