---
id: overview
order: 1
category: "Overview"
title: "m9sweeper v2 Overview"
summary: "Zero-bloat Kubernetes security platform in Rust + Pure Svelte 5 + DaisyUI v5 for K8s 1.31–1.38."
---

m9sweeper v2 unifies Trivy image scanning with CycloneDX SBOM inventory & cross-cluster package search, Kubernetes RBAC & Pod Security Admission (PSA) posture auditing, native Rustls HTTPS Validating Admission Webhooks (AdmissionReview v1), OPA Gatekeeper v3 (Rego v1), native pure-Rust Kubesec scoring, Falco runtime IDS (with optional bulkhead isolation), kube-bench CIS benchmarks, trivy-k8s Cluster Pentesting, Multi-Cluster Drift & SARIF 2.1.0 reporting, 6-component Live Health Probes, and a 100% in-browser Human-in-the-Loop AI Security Copilot (WebLLM Qwen3.5 4B/9B, OpenRouter Free, Ollama, Gemini, Anthropic, OpenAI) into a single low-memory Rust control plane (m9-dash, ultra-lean pure FROM scratch image with 0 OS packages, zero OpenSSL, zero unsafe-libyaml, in-house pure-Rust YAML 1.2 / SMTP / LDAPv3 BER / K8s REST, direct sqlx-postgres, UID 10050, native shell-free HEALTHCHECK & 0 Trivy CVEs across all severities) and tri-mode scanner (m9-trawler on FROM scratch, digest-pinned Trivy binary with 0 CVEs across all severities).

All workloads run under Kubernetes Pod Security Standards "restricted" (runAsNonRoot, readOnlyRootFilesystem, seccompProfile: RuntimeDefault, capabilities drop ALL) across the last 8 Kubernetes releases (1.31–1.38) with zero runtime npm dependencies and audited pure-Rust cryptography (zero OpenSSL).
