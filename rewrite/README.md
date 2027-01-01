# m9sweeper v2 (Rust + Pure Svelte 5 + DaisyUI v5)

A minimal-dependency, high-performance Kubernetes security platform rewritten in **Rust** (`m9-dash`, `m9-trawler`, `m9-shared`) and **Pure Svelte 5 + Tailwind CSS v4 + DaisyUI v5**, targeting **Kubernetes `1.34`–`1.38`** under **Pod Security Standards (`restricted`)**.

![m9sweeper v2 Walkthrough](docs/assets/m9sweeper-v2-demo.gif)

---

## Highlights

- **Ultra-Lean Supply Chain:**
  - **Backend:** Pure Rust (`unsafe_code = "forbid"`, zero OpenSSL, zero RabbitMQ, zero external Kubesec sidecar, banned-crate enforcement in [`deny.toml`](deny.toml)).
  - **Frontend & Docs:** Pure Svelte 5 + Vite + Tailwind CSS v4 + DaisyUI v5 with **zero runtime npm dependencies** (`"dependencies": {}`), pre-compressed with Brotli-11 & Gzip-9 (`37 kB` gzip JS) and embedded directly inside `m9-dash`.
  - **Container Footprint:** `ghcr.io/m9sweeper/dash` is **~17.7 MB** (`gcr.io/distroless/static-debian12:nonroot`, UID `1050`, `readOnlyRootFilesystem: true`).
- **Full Kubernetes Security Suite:**
  - **Trivy Image Scanning** (`m9-trawler` tri-mode `listen` / `scan` / `k8s-scan`, PostgreSQL `FOR UPDATE SKIP LOCKED` job queue, persistent DB TTL cache, pure-Rust AWS ECR SigV4 / GCR / AZCR / Basic auth).
  - **Validating Admission Webhook (`AdmissionReview v1`)** inspecting `containers`, `initContainers`, and `ephemeralContainers`.
  - **Policies & 5-Tier Exceptions** (including `Override` severity reclassification via `altSeverity`, `READ_ONLY` review workflow, and Automatic Temporary Exceptions).
  - **OPA Gatekeeper v3.24+ (`templates.gatekeeper.sh/v1`)** with embedded Rego v1 blueprints and zero-dependency `JsonSchemaForm`.
  - **Native Pure-Rust Kubesec** scoring in-process (zero external sidecar).
  - **Falco v0.45+ Runtime Security**, **kube-bench CIS**, **Cluster Pentest (`trivy k8s` + legacy `kube-hunter` compat)**, **8 Reports** (including printable `@media print` Security Audit Report), **24 v1-compatible Prometheus gauges**, **OAuth2/OIDC PKCE**, and **14-field LDAP**.
  - **Embedded Documentation** at `/docs/` (22 searchable guides) and **OpenAPI 3.1** at `/api/openapi.json` & `/doc/`.

---

## Quick Start (Kubernetes `1.34`–`1.38` via Helm 3)

```bash
kubectl create namespace m9sweeper-system
kubectl label namespace m9sweeper-system pod-security.kubernetes.io/enforce=restricted

helm upgrade --install m9sweeper ./charts/m9sweeper \
  --namespace m9sweeper-system \
  --set global.encryptionKey="$(openssl rand -hex 32)" \
  --set dash.validatingWebhook.enabled=true \
  --set trivyK8s.enabled=true
```

Then port-forward and open `http://localhost:3000`:

```bash
kubectl -n m9sweeper-system port-forward svc/m9sweeper-dash 3000:3000
```

---

## Local Development & Automated Testing (Linux / WSL 2)

1. **Bootstrap Linux / WSL 2 tooling** (Docker Engine CE, Rust `1.100.1`, Node 24, `kubectl`, `helm`, `k3d`, `kubeconform`, `trivy`):
   ```bash
   bash scripts/bootstrap-wsl.sh
   ```
2. **Run Rust unit, property & router tests + Clippy:**
   ```bash
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```
3. **Run Frontend & Docs checks, Vitest & production builds:**
   ```bash
   (cd frontend && npm run check && npm test && npm run build)
   (cd docs && npm run check && npm run build)
   ```
4. **Run live PostgreSQL 19 + `m9-dash` + Playwright E2E suite:**
   ```bash
   bash scripts/run-live-e2e.sh
   ```
5. **Run the full multi-version `k3d` (k3s `1.34`–`1.37`) uninstall/reinstall + live Playwright E2E matrix:**
   ```bash
   bash scripts/run-k3s-e2e-matrix.sh
   ```

---

## Architecture & Specifications

- Agent & Contributor Guidelines: [`AGENTS.md`](AGENTS.md)
- Complete 7-Part Technical Specification: [`specification/README.md`](specification/README.md)
- Embedded Documentation Source: [`docs/src/content/guides.ts`](docs/src/content/guides.ts)
- Helm Chart: [`charts/m9sweeper/`](charts/m9sweeper/)

## License

Apache License 2.0
