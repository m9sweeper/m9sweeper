<div align="center">

  <img src="assets/logo.png" alt="m9sweeper logo" width="180" height="auto" />
  <h1>m9sweeper v2</h1>

  <p>
    <strong>Ultra-Lean Kubernetes Security Platform in Rust + Pure Svelte 5 + DaisyUI v5</strong><br />
    Kubernetes <code>1.31</code>–<code>1.38</code> &middot; Pod Security Standards <code>restricted</code> &middot; <code>FROM scratch</code> (0 CVEs)
  </p>

  <p>
    <a href="https://github.com/m9sweeper/m9sweeper/actions/workflows/ci.yaml">
      <img src="https://github.com/m9sweeper/m9sweeper/actions/workflows/ci.yaml/badge.svg" alt="CI" />
    </a>
    <a href="https://github.com/m9sweeper/m9sweeper/graphs/contributors">
      <img src="https://img.shields.io/github/contributors/m9sweeper/m9sweeper" alt="contributors" />
    </a>
    <a href="https://github.com/m9sweeper/m9sweeper/stargazers">
      <img src="https://img.shields.io/github/stars/m9sweeper/m9sweeper" alt="stars" />
    </a>
    <a href="https://github.com/m9sweeper/m9sweeper/issues/">
      <img src="https://img.shields.io/github/issues/m9sweeper/m9sweeper" alt="open issues" />
    </a>
    <a href="https://github.com/m9sweeper/m9sweeper/blob/main/LICENSE">
      <img src="assets/license.svg" alt="Apache-2.0 License" />
    </a>
  </p>

  <h4>
    <a href="https://m9sweeper.github.io/m9sweeper/">Documentation</a>
    <span> &middot; </span>
    <a href="#quick-start-kubernetes-131138-via-helm-3">Quick Start</a>
    <span> &middot; </span>
    <a href="https://github.com/m9sweeper/m9sweeper/issues/">Report Bug</a>
    <span> &middot; </span>
    <a href="https://github.com/m9sweeper/m9sweeper/issues/">Request Feature</a>
  </h4>
</div>

<br />

<div align="center">
  <img src="docs/assets/m9sweeper-v2-demo.gif" alt="m9sweeper v2 Walkthrough" />
</div>

---

## Highlights

- **Ultra-Lean Supply Chain & Zero-CVE Containers:**
  - **Backend (`crates/`):** Pure Rust (`unsafe_code = "forbid"`, **179 normal crates** — zero OpenSSL, zero RabbitMQ, zero external Kubesec sidecar, in-house safe-Rust YAML 1.2 / async SMTP / LDAPv3 BER / K8s REST, direct `sqlx-core` + `sqlx-postgres`, banned-crate policy in [`deny.toml`](deny.toml)).
  - **Frontend (`frontend/`):** Pure Svelte 5 + Vite + Tailwind CSS v4 + DaisyUI v5 with **zero runtime npm dependencies** (`"dependencies": {}`), Brotli-11 & Gzip-9 pre-compressed (`~78 kB` gzip JS including the 6-provider AI Copilot) and embedded directly inside `m9-dash`.
  - **Documentation (`docs/`):** Plain Markdown (`docs/content/*.md`) compiled to static HTML + instant search by a **zero-dependency Node builder** (`docs/build.mjs`, zero frameworks, zero `node_modules`) — both embedded at `/docs/` inside `m9-dash` and published to GitHub Pages.
  - **Containers (`docker/`):** Both `ghcr.io/m9sweeper/dash` (~9.5 MB) and `ghcr.io/m9sweeper/trawler` (digest-pinned Trivy) run on pure **`FROM scratch`** (0 OS packages, 0 shell, UID/GID `10050`, `readOnlyRootFilesystem: true`, native shell-free `HEALTHCHECK`, multi-arch `linux/amd64` + `linux/arm64`) with **0 Trivy CVEs across all severities**.
- **Complete Kubernetes Security Suite:**
  - **In-Browser AI Security Copilot (Human-in-the-Loop):** Right-docked, 100% in-browser AI analyst & remediation planner supporting **WebLLM** (`Qwen3.5 4B` / `9B`), **OpenRouter** (`openrouter/free`), **Ollama**, **Gemini**, **Anthropic**, and **OpenAI**. Tier-1 read tools execute automatically; Tier-2 mutations require explicit **Plan → Approve → Execute** human review with RBAC pre-flight and `audit_logs`.
  - **Trivy Image Scanning & CycloneDX SBOM Inventory:** PostgreSQL `FOR UPDATE SKIP LOCKED` job queue (no RabbitMQ), persistent Trivy DB TTL cache + automatic `fanal` cache pruning, `GOMEMLIMIT`/`GOMAXPROCS` safety caps, bulk `Scan All`, cross-cluster `"Where is Package X Running?"` search (`/api/sbom/search?package=openssl&ltVersion=3.0.15`), and per-image CycloneDX JSON export.
  - **Kubernetes RBAC & Pod Security Admission (PSA) Posture Audit:** Flags `cluster-admin` / wildcard `*` `ClusterRoleBinding`s and namespaces missing `pod-security.kubernetes.io/enforce=restricted`.
  - **Validating Admission Webhook (`AdmissionReview v1` over Native Rustls HTTPS `:443 -> :8443`):** Inspects `containers`, `initContainers`, and `ephemeralContainers`, blocking unscanned and non-compliant pods with HTTP `403`.
  - **OPA Gatekeeper v3 (`templates.gatekeeper.sh/v1`):** Embedded Rego v1 `targets[].code` blueprints, CRD discovery, one-click template deploy, and `dryrun`/`warn`/`deny` Constraint CRUD.
  - **Native Rust Kubesec**, **Project Falco Runtime Security + Bulkhead Isolation (`M9_SERVER_MODE=falco-only`)**, **kube-bench CIS**, **Cluster Pentest (`trivy k8s`)**, **Multi-Cluster Drift & SARIF 2.1.0**, **Printable Security Audit Report**, **6-Component Live Health Probes**, **24 Prometheus Gauges**, **OAuth2/OIDC PKCE**, and **14-Field LDAP/AD**.

---

## Quick Start (Kubernetes `1.31`–`1.38` via Helm 3)

```bash
kubectl create namespace m9sweeper-system
kubectl label namespace m9sweeper-system pod-security.kubernetes.io/enforce=restricted

helm repo add m9sweeper https://m9sweeper.github.io/m9sweeper
helm repo update

helm upgrade --install m9sweeper m9sweeper/m9sweeper \
  --namespace m9sweeper-system \
  --set global.encryptionKey="$(openssl rand -hex 32)" \
  --set global.apiKey="m9s_trawler.$(openssl rand -hex 16)" \
  --set dash.validatingWebhook.enabled=true \
  --set dash.falco.bulkhead=true \
  --set trivyK8s.enabled=true
```

Or install directly from a local clone with `./charts/m9sweeper`. Then port-forward and open `http://localhost:3000`:

```bash
kubectl -n m9sweeper-system port-forward svc/m9sweeper-dash 3000:3000
```

> **Upgrading from m9sweeper v1 (`1.x`)?**
> m9sweeper v2 is a major architectural release (Rust + PostgreSQL job queue + Argon2id + unified Helm chart). Historical v1 source is archived on branch `release/v1` and v1 Helm charts (`1.2.0`–`1.6.0`) remain available in `https://m9sweeper.github.io/m9sweeper`.

---

## Local Development & Automated Testing

1. **Bootstrap Linux / WSL 2 tooling** (Docker Engine CE, Rust `1.100.1`, Node 24, `kubectl`, `helm`, `k3d`, `kubeconform`, `trivy`):
   ```bash
   bash scripts/bootstrap-wsl.sh
   ```
2. **Build zero-framework Markdown docs & Svelte 5 frontend:**
   ```bash
   node docs/build.mjs --check && node docs/build.mjs
   (cd frontend && npm ci && npm run check && npm test && npm run build)
   ```
3. **Run Rust fmt, Clippy (`-D warnings`), and workspace unit tests:**
   ```bash
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```
4. **Run live PostgreSQL 19 `EXPLAIN` index tests + Playwright E2E suite:**
   ```bash
   bash scripts/run-live-e2e.sh
   ```
5. **Run the 8-version Kubernetes Helm + `kubeconform` schema matrix (`1.31`–`1.38`) and live `k3d` full-cluster E2E matrix:**
   ```bash
   TIERS=unit bash tests/k8s-matrix/run-matrix.sh
   bash scripts/run-k3s-e2e-matrix.sh
   ```
   GitHub Actions CI ([`.github/workflows/ci.yaml`](.github/workflows/ci.yaml)) runs the entire pipeline on standard free-tier `ubuntu-latest` runners (≤ 2.2 GiB peak RAM per job) using stripped `k3d`, [`charts/m9sweeper/values-ci.yaml`](charts/m9sweeper/values-ci.yaml), pre-built `FROM scratch` image artifacts, and single-worker Chromium (`--workers=1`).

---

## Architecture & Specifications

- Engineering & Contributor Guide: [`AGENTS.md`](AGENTS.md)
- Complete Technical Specification: [`docs/specification/README.md`](docs/specification/README.md)
- Markdown Documentation Source: [`docs/content/`](docs/content/) (`node docs/build.mjs`)
- Helm Chart: [`charts/m9sweeper/`](charts/m9sweeper/)
- Security Policy: [`SECURITY.md`](SECURITY.md)

---

## Contributors

The initial project was created by team members at Intelletive Consulting, and we welcome contributions from everyone ([emoji key](https://allcontributors.org/docs/en/emoji-key)):

<!-- ALL-CONTRIBUTORS-LIST:START - Do not remove or modify this section -->
<!-- prettier-ignore-start -->
<!-- markdownlint-disable -->
<table>
  <tbody>
    <tr>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/jacobbeasley"><img src="https://avatars.githubusercontent.com/u/433581?v=4?s=100" width="100px;" alt="Jacob Beasley"/><br /><sub><b>Jacob Beasley</b></sub></a><br /><a href="https://github.com/m9sweeper/m9sweeper/commits?author=jacobbeasley" title="Code">💻</a> <a href="https://github.com/m9sweeper/m9sweeper/commits?author=jacobbeasley" title="Documentation">📖</a> <a href="#research-jacobbeasley" title="Research">🔬</a> <a href="#projectManagement-jacobbeasley" title="Project Management">📆</a> <a href="#infra-jacobbeasley" title="Infrastructure (Hosting, Build-Tools, etc)">🚇</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://www.linkedin.com/in/jason-woodman-8604476/"><img src="assets/jason.jpeg" width="100px;" alt="jasonWoodman"/><br /><sub><b>jasonWoodman</b></sub></a><br /><a href="https://github.com/m9sweeper/m9sweeper/commits?author=jasonWoodman" title="Code">💻</a> <a href="https://github.com/m9sweeper/m9sweeper/commits?author=jasonWoodman" title="Documentation">📖</a> <a href="#research-jasonWoodman" title="Research">🔬</a> <a href="#projectManagement-jasonWoodman" title="Project Management">📆</a> <a href="#infra-jasonWoodman" title="Infrastructure (Hosting, Build-Tools, etc)">🚇</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/brandan-schmitz"><img src="https://avatars.githubusercontent.com/u/6267549?v=4?s=100" width="100px;" alt="Brandan Schmitz"/><br /><sub><b>Brandan Schmitz</b></sub></a><br /><a href="https://github.com/m9sweeper/m9sweeper/commits?author=brandan-schmitz" title="Code">💻</a> <a href="#infra-brandan-schmitz" title="Infrastructure (Hosting, Build-Tools, etc)">🚇</a> <a href="https://github.com/m9sweeper/m9sweeper/commits?author=brandan-schmitz" title="Documentation">📖</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/KBerndt10"><img src="https://avatars.githubusercontent.com/u/64435961?v=4?s=100" width="100px;" alt="KBerndt10"/><br /><sub><b>KBerndt10</b></sub></a><br /><a href="https://github.com/m9sweeper/m9sweeper/commits?author=KBerndt10" title="Code">💻</a> <a href="#infra-KBerndt10" title="Infrastructure (Hosting, Build-Tools, etc)">🚇</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://www.linkedin.com/in/becky-saunders/"><img src="assets/becky-saunders.jpeg" width="100px;" alt="beckysaunders94"/><br /><sub><b>beckysaunders94</b></sub></a><br /><a href="https://github.com/m9sweeper/m9sweeper/commits?author=beckysaunders94" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/sunny1304int"><img src="https://avatars.githubusercontent.com/u/55746651?v=4?s=100" width="100px;" alt="Farhan Tanvir"/><br /><sub><b>Farhan Tanvir</b></sub></a><br /><a href="https://github.com/m9sweeper/m9sweeper/commits?author=sunny1304int" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/jshoberg"><img src="https://avatars.githubusercontent.com/u/47117895?v=4?s=100" width="100px;" alt="jshoberg"/><br /><sub><b>jshoberg</b></sub></a><br /><a href="https://github.com/m9sweeper/m9sweeper/commits?author=jshoberg" title="Code">💻</a></td>
    </tr>
    <tr>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/charisprose"><img src="assets/generic-female-icon.jpg" width="100px;" alt="charisprose"/><br /><sub><b>charisprose</b></sub></a><br /><a href="https://github.com/m9sweeper/m9sweeper/commits?author=charisprose" title="Code">💻</a> <a href="https://github.com/m9sweeper/m9sweeper/commits?author=charisprose" title="Tests">⚠️</a></td>
      <td align="center" valign="top" width="14.28%"><a href="http://www.tariquemahmud.net/"><img src="https://avatars.githubusercontent.com/u/2160924?v=4?s=100" width="100px;" alt="Gazi Tarique Mahmud"/><br /><sub><b>Gazi Tarique Mahmud</b></sub></a><br /><a href="https://github.com/m9sweeper/m9sweeper/commits?author=tarique313" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="http://www.intelletive-bd.com/"><img src="https://avatars.githubusercontent.com/u/15213083?v=4?s=100" width="100px;" alt="Shibly"/><br /><sub><b>Shibly</b></sub></a><br /><a href="https://github.com/m9sweeper/m9sweeper/commits?author=sforkani" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/sabbirali"><img src="https://avatars.githubusercontent.com/u/1538742?v=4?s=100" width="100px;" alt="sabbirali"/><br /><sub><b>sabbirali</b></sub></a><br /><a href="https://github.com/m9sweeper/m9sweeper/commits?author=sabbirali" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/GrantWK"><img src="https://avatars.githubusercontent.com/u/17361213?v=4?s=100" width="100px;" alt="Grant Keiner"/><br /><sub><b>Grant Keiner</b></sub></a><br /><a href="https://github.com/m9sweeper/m9sweeper/commits?author=GrantWK" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://github.com/grantoenges"><img src="https://avatars.githubusercontent.com/u/91495894?v=4?s=100" width="100px;" alt="grantoenges"/><br /><sub><b>grantoenges</b></sub></a><br /><a href="https://github.com/m9sweeper/m9sweeper/commits?author=grantoenges" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://www.linkedin.com/in/maggie-tian-cs/"><img src="assets/maggie-tian.jpeg" width="100px;" alt="Maggie Tian"/><br /><sub><b>Maggie Tian</b></sub></a><br /><a href="https://www.linkedin.com/in/maggie-tian-cs" title="Code">💻</a></td>
    </tr>
    <tr>
      <td align="center" valign="top" width="14.28%"><img src="?s=100" width="100px;" alt="Rakibul Rushel"/><br /><sub><b>Rakibul Rushel</b></sub><br /><a href="https://github.com/m9sweeper/m9sweeper/commits?author=" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><img src="?s=100" width="100px;" alt="Jobayer Ahmed"/><br /><sub><b>Jobayer Ahmed</b></sub><br /><a href="https://github.com/m9sweeper/m9sweeper/commits?author=" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><img src="?s=100" width="100px;" alt="Steve Gagnon"/><br /><sub><b>Steve Gagnon</b></sub><br /><a href="https://github.com/m9sweeper/m9sweeper/commits?author=" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://www.linkedin.com/in/abm-khorshed-alam-rifat-a9945b126"><img src="assets/khorshed-alam.jpeg" width="100px;" alt="Khorshed Alam"/><br /><sub><b>Khorshed Alam</b></sub></a><br /><a href="https://www.linkedin.com/in/abm-khorshed-alam-rifat-a9945b126/" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://www.linkedin.com/in/vellankikoti/"><img src="https://avatars.githubusercontent.com/u/38071840?v=4?s=100" width="100px;" alt="Koti Vellanki"/></a><br /><sub><b>Koti Vellanki</b></sub><br /><a href="https://www.linkedin.com/in/vellankikoti/" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://www.linkedin.com/in/sahil-narang-bab6a2135/"><img src="assets/sahil-narang.jpeg" width="100px;" alt="Sahil Narang"/><br /><sub><b>Sahil Narang</b></sub></a><br /><a href="https://github.com/m9sweeper/m9sweeper/commits?author=" title="Code">💻</a> <a href="#infra" title="Infrastructure (Hosting, Build-Tools, etc)">🚇</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://www.linkedin.com/in/shahriyasiddique/"><img src="assets/shahriya-siddique.jpeg" width="100px;" alt="Shahriya Siddique"/><br /><sub><b>Shahriya Siddique</b></sub></a><br /><a href="https://github.com/m9sweeper/m9sweeper/commits?author=" title="Code">💻</a></td>
    </tr>
    <tr>
      <td align="center" valign="top" width="14.28%"><a href="https://www.linkedin.com/in/rrprodhan/"><img src="assets/raiyan-rashid.jpeg" width="100px;" alt="Raiyan Prodhan"/><br /><sub><b>Raiyan Prodhan</b></sub></a><br /><a href="https://github.com/m9sweeper/m9sweeper/commits?author=" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://www.linkedin.com/in/kristin-sandness/"><img src="assets/generic-female-icon.jpg" width="100px;" alt="Kristin Sandness"/><br /><sub><b>Kristin Sandness</b></sub></a><br /><a href="https://github.com/m9sweeper/m9sweeper/commits?author=" title="Code">💻</a></td>
      <td align="center" valign="top" width="14.28%"><a href="https://www.linkedin.com/in/samer-chandra-sarker-khokon-a2191b59/"><img src="assets/samer-sarker.jpeg" width="100px;" alt="Samer Sarker"/><br /><sub><b>Samer Sarker</b></sub></a><br /><a href="https://github.com/m9sweeper/m9sweeper/commits?author=" title="Code">💻</a></td>
    </tr>
  </tbody>
</table>

<!-- markdownlint-restore -->
<!-- prettier-ignore-end -->

<!-- ALL-CONTRIBUTORS-LIST:END -->

## License

Distributed under the Apache License 2.0. See [`LICENSE`](LICENSE) for details.
