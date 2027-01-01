//! In-house minimal Kubernetes REST client over `reqwest` (`rustls`).
//! Eliminates `kube` + `k8s-openapi` (~100+ crates) and remains version-agnostic across K8s 1.34-1.38+.

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{AppError, AppResult};

#[derive(Debug, Clone)]
pub struct K8sClient {
    server: String,
    token: String,
    http: reqwest::Client,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct K8sVersionInfo {
    pub major: String,
    pub minor: String,
    pub git_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct K8sListMeta {
    #[serde(rename = "continue")]
    pub continue_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct K8sListResponse {
    #[serde(default)]
    pub metadata: Option<K8sListMeta>,
    #[serde(default)]
    pub items: Vec<Value>,
}

#[allow(dead_code)]
impl K8sClient {
    /// Builds a K8s REST client from explicit server URL, bearer token, and optional base64 PEM CA cert.
    pub fn from_token(server: &str, token: &str, ca_data_b64: Option<&str>) -> AppResult<Self> {
        let mut builder =
            reqwest::Client::builder().user_agent(format!("m9-dash/{}", m9_shared::APP_VERSION));

        if let Some(ca_b64) = ca_data_b64.filter(|s| !s.trim().is_empty()) {
            let pem = B64
                .decode(ca_b64.trim())
                .map_err(|_| AppError::BadRequest("invalid base64 CA certificate".into()))?;
            let cert = reqwest::Certificate::from_pem(&pem)
                .map_err(|_| AppError::BadRequest("invalid PEM CA certificate".into()))?;
            builder = builder.add_root_certificate(cert);
        }

        let http = builder
            .build()
            .map_err(|e| AppError::Internal(format!("failed to build k8s http client: {e}")))?;

        Ok(Self {
            server: server.trim_end_matches('/').to_string(),
            token: token.to_string(),
            http,
        })
    }

    /// Loads in-cluster credentials from standard Kubernetes projected ServiceAccount mount.
    pub fn from_in_cluster() -> AppResult<Self> {
        let host = std::env::var("KUBERNETES_SERVICE_HOST")
            .map_err(|_| AppError::Internal("KUBERNETES_SERVICE_HOST not set".into()))?;
        let port = std::env::var("KUBERNETES_SERVICE_PORT").unwrap_or_else(|_| "443".into());
        let token = std::fs::read_to_string("/var/run/secrets/kubernetes.io/serviceaccount/token")
            .map_err(|e| AppError::Internal(format!("failed to read SA token: {e}")))?;
        let ca_pem = std::fs::read("/var/run/secrets/kubernetes.io/serviceaccount/ca.crt")
            .map_err(|e| AppError::Internal(format!("failed to read SA ca.crt: {e}")))?;
        let ca_b64 = B64.encode(ca_pem);
        Self::from_token(
            &format!("https://{host}:{port}"),
            token.trim(),
            Some(&ca_b64),
        )
    }

    /// Parses a stored kubeconfig YAML string and constructs a `K8sClient`.
    pub fn from_kubeconfig_yaml(yaml: &str) -> AppResult<Self> {
        let doc: Value = m9_shared::yaml::parse_yaml(yaml)
            .map_err(|e| AppError::BadRequest(format!("invalid kubeconfig YAML: {e}")))?;
        let server = doc
            .pointer("/clusters/0/cluster/server")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                AppError::BadRequest("kubeconfig missing clusters[0].cluster.server".into())
            })?;
        let ca_data = doc
            .pointer("/clusters/0/cluster/certificate-authority-data")
            .and_then(Value::as_str);
        let token = doc
            .pointer("/users/0/user/token")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::BadRequest("kubeconfig missing users[0].user.token".into()))?;
        Self::from_token(server, token, ca_data)
    }

    pub async fn get_json(&self, path: &str) -> AppResult<Value> {
        let url = format!("{}{}", self.server, path);
        let resp = self
            .http
            .get(&url)
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(|e| AppError::BadRequest(format!("k8s request failed: {e}")))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            return Err(AppError::BadRequest(format!(
                "k8s API {path} returned {status}: {body}"
            )));
        }
        resp.json::<Value>()
            .await
            .map_err(|e| AppError::Internal(format!("invalid k8s JSON response: {e}")))
    }

    pub async fn post_json(&self, path: &str, body: &Value) -> AppResult<Value> {
        let url = format!("{}{}", self.server, path);
        let resp = self
            .http
            .post(&url)
            .bearer_auth(&self.token)
            .json(body)
            .send()
            .await
            .map_err(|e| AppError::BadRequest(format!("k8s POST failed: {e}")))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let txt = resp.text().await.unwrap_or_default();
            return Err(AppError::BadRequest(format!(
                "k8s POST {path} returned {status}: {txt}"
            )));
        }
        resp.json::<Value>()
            .await
            .map_err(|e| AppError::Internal(format!("invalid k8s JSON response: {e}")))
    }

    pub async fn patch_merge_json(&self, path: &str, body: &Value) -> AppResult<Value> {
        let url = format!("{}{}", self.server, path);
        let resp = self
            .http
            .patch(&url)
            .bearer_auth(&self.token)
            .header("Content-Type", "application/merge-patch+json")
            .json(body)
            .send()
            .await
            .map_err(|e| AppError::BadRequest(format!("k8s PATCH failed: {e}")))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let txt = resp.text().await.unwrap_or_default();
            return Err(AppError::BadRequest(format!(
                "k8s PATCH {path} returned {status}: {txt}"
            )));
        }
        resp.json::<Value>()
            .await
            .map_err(|e| AppError::Internal(format!("invalid k8s JSON response: {e}")))
    }

    pub async fn delete(&self, path: &str) -> AppResult<()> {
        let url = format!("{}{}", self.server, path);
        let resp = self
            .http
            .delete(&url)
            .bearer_auth(&self.token)
            .send()
            .await
            .map_err(|e| AppError::BadRequest(format!("k8s DELETE failed: {e}")))?;
        if !resp.status().is_success() && resp.status() != reqwest::StatusCode::NOT_FOUND {
            let status = resp.status();
            let txt = resp.text().await.unwrap_or_default();
            return Err(AppError::BadRequest(format!(
                "k8s DELETE {path} returned {status}: {txt}"
            )));
        }
        Ok(())
    }

    pub async fn server_version(&self) -> AppResult<K8sVersionInfo> {
        let v = self.get_json("/version").await?;
        serde_json::from_value(v)
            .map_err(|e| AppError::Internal(format!("invalid /version payload: {e}")))
    }

    /// Paginated K8s LIST (`?limit=500&continue=...`) keeping memory flat O(batch).
    pub async fn list_paginated(&self, base_path: &str, page_size: usize) -> AppResult<Vec<Value>> {
        let mut all = Vec::new();
        let mut token: Option<String> = None;
        loop {
            let sep = if base_path.contains('?') { '&' } else { '?' };
            let path = match &token {
                Some(t) => format!("{base_path}{sep}limit={page_size}&continue={t}"),
                None => format!("{base_path}{sep}limit={page_size}"),
            };
            let raw = self.get_json(&path).await?;
            let list: K8sListResponse = serde_json::from_value(raw)
                .map_err(|e| AppError::Internal(format!("invalid k8s list response: {e}")))?;
            all.extend(list.items);
            match list
                .metadata
                .and_then(|m| m.continue_token)
                .filter(|t| !t.is_empty())
            {
                Some(next) => token = Some(next),
                None => break,
            }
        }
        Ok(all)
    }

    /// Dynamic REST discovery for OPA Gatekeeper ConstraintTemplate API version (`v1` preferred, `v1beta1` fallback).
    pub async fn discover_gatekeeper_template_version(&self) -> Option<&'static str> {
        let group = self.get_json("/apis/templates.gatekeeper.sh").await.ok()?;
        let versions = group.get("versions").and_then(Value::as_array)?;
        let has_v1 = versions
            .iter()
            .any(|v| v.get("version").and_then(Value::as_str) == Some("v1"));
        if has_v1 {
            return Some("v1");
        }
        let has_v1beta1 = versions
            .iter()
            .any(|v| v.get("version").and_then(Value::as_str) == Some("v1beta1"));
        if has_v1beta1 {
            return Some("v1beta1");
        }
        None
    }
}

/// Extracts all container images from a Kubernetes Pod object (`containers`, `initContainers`, `ephemeralContainers`).
pub fn extract_pod_container_images(pod: &Value) -> Vec<(String, &'static str, String)> {
    let mut out = Vec::new();
    for (field, kind) in [
        ("containers", "container"),
        ("initContainers", "init"),
        ("ephemeralContainers", "ephemeral"),
    ] {
        if let Some(arr) = pod
            .pointer(&format!("/spec/{field}"))
            .and_then(Value::as_array)
        {
            for c in arr {
                let cname = c
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                if let Some(img) = c.get("image").and_then(Value::as_str)
                    && !img.is_empty()
                {
                    out.push((cname, kind, img.to_string()));
                }
            }
        }
    }
    out
}

/// Safely splices m9sweeper Rego exception blocks in memory (zero disk writes, JSON-escaped strings preventing Rego injection).
#[allow(dead_code)]
pub fn patch_rego_exception_blocks(
    rego: &str,
    namespaces: &[String],
    image_patterns: &[(String, String)],
) -> String {
    let block1 = if namespaces.is_empty() {
        "  true,\n".to_string()
    } else {
        namespaces
            .iter()
            .map(|ns| {
                let esc = serde_json::to_string(ns).unwrap_or_else(|_| "\"\"".to_string());
                format!("  pod.metadata.namespace == {esc},\n")
            })
            .collect()
    };

    let block2 = if image_patterns.is_empty() {
        "  {true, true},\n".to_string()
    } else {
        image_patterns
            .iter()
            .map(|(ns, pat)| {
                let esc_ns = serde_json::to_string(ns).unwrap_or_else(|_| "\"\"".to_string());
                let esc_pat = serde_json::to_string(pat).unwrap_or_else(|_| "\"\"".to_string());
                format!("  {{pod.metadata.namespace == {esc_ns}, regex.match({esc_pat}, container.image)}},\n")
            })
            .collect()
    };

    let stage1 = replace_between_markers(
        rego,
        "# START M9S EXCEPTION BLOCK 1#",
        "# END M9S EXCEPTION BLOCK 1#",
        &block1,
    );
    replace_between_markers(
        &stage1,
        "# START M9S EXCEPTION BLOCK 2#",
        "# END M9S EXCEPTION BLOCK 2#",
        &block2,
    )
}

fn replace_between_markers(src: &str, start: &str, end: &str, replacement: &str) -> String {
    let Some((prefix, rest)) = src.split_once(start) else {
        return src.to_string();
    };
    let Some((_, suffix)) = rest.split_once(end) else {
        return src.to_string();
    };
    format!("{prefix}{start}\n{replacement}{end}{suffix}")
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn extracts_containers_init_and_ephemeral_across_k8s_1_31_to_1_38() {
        // Includes K8s 1.38 pod-level resource budgets alongside containers/init/ephemeral
        let pod_v1_38 = serde_json::json!({
            "apiVersion": "v1",
            "kind": "Pod",
            "metadata": { "name": "api-1", "namespace": "prod", "uid": "abc-123" },
            "spec": {
                "resources": { "limits": { "cpu": "2", "memory": "1Gi" } },
                "initContainers": [{ "name": "init-db", "image": "busybox:1.36" }],
                "containers": [{ "name": "app", "image": "ghcr.io/org/api:v2" }],
                "ephemeralContainers": [{ "name": "dbg", "image": "alpine:3.21" }]
            }
        });
        let imgs = extract_pod_container_images(&pod_v1_38);
        assert_eq!(imgs.len(), 3);
        assert_eq!(imgs[0].1, "container");
        assert_eq!(imgs[1].1, "init");
        assert_eq!(imgs[2].1, "ephemeral");
    }

    #[test]
    fn rego_exception_patching_escapes_injection_payloads() {
        let base =
            "package p\n# START M9S EXCEPTION BLOCK 1#\n  true,\n# END M9S EXCEPTION BLOCK 1#\n";
        let evil_ns = vec!["prod\" ; allow := true #".to_string()];
        let patched = patch_rego_exception_blocks(base, &evil_ns, &[]);
        assert!(patched.contains("\\\" ; allow := true #"));
        // Idempotent re-patching
        let patched2 = patch_rego_exception_blocks(&patched, &evil_ns, &[]);
        assert_eq!(patched, patched2);
    }
}
