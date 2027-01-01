# 07 — Local Machine Assessment & Testing Execution Plan

> **Scope:** Hardware & toolchain audit of this workstation, exact one-time bootstrap steps (Docker/Podman/WSL2 + K8s CLIs), Windows/PowerShell + WSL2 ergonomics, and the 4 local testing loops from 3-second unit tests up to the full 5-version Kubernetes (`1.34`–`1.38`) matrix.

---

## 1. Current Workstation Audit

| Resource / Tool | Current State | Assessment |
|---|---|---|
| **OS** | Windows 11 Pro (Build 26300) | Full Hyper-V + WSL2 support |
| **CPU** | AMD Ryzen 7 5800X3D (8 cores / 16 threads) | Fast Rust builds & parallel E2E execution |
| **RAM** | **128 GB** (75.4 GB free) | Easily runs multiple K8s clusters (`1.34`–`1.38`) concurrently |
| **Storage** | `C:` 145 GB free · `E:` 766 GB free · `F:` 6.1 TB free | Recommend placing WSL2/container VM disks on `E:` to keep `C:` spacious |
| **Virtualization** | `HypervisorPresent: True`, `VirtualizationFirmwareEnabled: True` | Ready immediately — no BIOS changes needed |
| **Rust** | **`rustc 1.100.1` / `cargo 1.100.1`** (`x86_64-pc-windows-msvc`) at `%USERPROFILE%\.cargo\bin` | Exact target version already installed! Needs `%USERPROFILE%\.cargo\bin` added to `PATH` |
| **C++ Build Tools** | Visual Studio Build Tools 2022 | Ready for native Windows Rust builds |
| **Node / npm** | **`node v24.16.0` / `npm 11.13.0`** | Ready for Svelte 5, Vite, Vitest, Playwright |
| **Package Managers** | `winget v1.30.320`, `choco 2.3.0`, Git Bash | Ready for scripted CLI installs |
| **WSL 2** | **Not installed yet** | Required for Linux containers, `musl` static builds, `k3d`/`kind` |
| **Container Engine** | **Neither Docker nor Podman installed yet** | Choose Option A or B below |
| **K8s & Security CLIs** | Missing: `kubectl`, `helm`, `k3d`, `kind`, `kubeconform`, `trivy`, `cargo-audit`, `cargo-deny` | Installed in ~2 minutes via bootstrap script below |

---

## 2. Standard Local Environment — WSL 2 (Ubuntu 24.04 LTS)

**WSL 2 (Ubuntu 24.04 LTS)** is the standard local development and testing environment on Windows. Running Rust builds, Docker Engine CE (or Podman), `k3d`/`kind`, `trivy`, `kubeconform`, and Playwright directly inside WSL 2 gives:
- **Zero commercial licensing restrictions** (native Docker Engine CE inside Ubuntu 24.04 — no Docker Desktop required).
- **Native Linux speed & `musl` static builds** (fast ext4 I/O, zero NTFS bind-mount penalty).
- **Seamless multi-version K8s matrix (`1.34`–`1.38`)** via `k3d` and `kind` leveraging this machine's 128 GB host RAM.
- **Recommended `%USERPROFILE%\.wslconfig`** (allocates generous headroom without impacting Windows):
  ```ini
  [wsl2]
  memory=24GB
  processors=12
  swap=8GB
  networkingMode=mirrored
  ```
- *(Optional)* Move the Ubuntu WSL2 `.vhdx` to `E:\wsl\` (`wsl --manage Ubuntu-24.04 --move E:\wsl\Ubuntu-24.04`) to keep `C:` clean.

---

## 3. One-Time WSL 2 Bootstrap

### Step 1 — Windows Administrator PowerShell (once)
```powershell
powercfg /h off
wsl --install -d Ubuntu-24.04
# Reboot if prompted, then launch Ubuntu-24.04
```

### Step 2 — Inside WSL 2 Ubuntu 24.04 (automated)
```bash
bash /mnt/c/Users/jacob/projects/m9sweeper/rewrite/scripts/bootstrap-wsl.sh
```
This installs: Docker Engine CE (with `$USER` in the `docker` group), Rust `1.100.1` + `x86_64-unknown-linux-musl` target, `cargo-audit`, `cargo-deny`, `sqlx-cli` (`rustls`), Node 24 LTS, `kubectl`, `helm`, `k3d`, `kind`, `trivy`, and `kubeconform`.

*(Windows-native fallback: `rustc 1.100.1` and `node v24.16.0` are already installed on Windows, so Loop 1 pure-Rust unit tests, `clippy`, `svelte-check`, and `vitest` also run natively in PowerShell.)*

---

## 4. The 4 Local Testing Loops (Right-Sized for This Machine)

### Loop 1 — Instant Inner Loop (~3–5 seconds · **No Containers Required**)
Works **today** immediately once Phase 0 exists (even before installing WSL2/Docker!):
- `cargo test --workspace --lib` — Pure-Rust unit & `proptest` suites: Compliance engine (including `Override` `alt_severity` & temp exceptions), OCI image reference parser, Native Rust Kubesec scorer, Trivy JSON parser, AWS SigV4 vectors, XChaCha20-Poly1305 crypto, Gatekeeper in-memory Rego escaping, and **K8s 1.34–1.38 golden API fixture deserialization**.
- `cargo clippy --workspace --all-targets -- -D warnings` + `cargo deny check` + `cargo audit`.
- `npm --prefix frontend run check && npm --prefix frontend test` — `svelte-check` + `vitest` component tests (`DataTable`, `SvgChart`, `JsonSchemaForm`, `RoleGate`, `api/client.ts`).
- `helm lint charts/m9sweeper --strict` + `kubeconform` schema validation across **K8s 1.34, 1.35, 1.36, 1.37, 1.38**.

### Loop 2 — Services Integration Loop (~15–30 seconds · Docker/Podman Compose)
Spins up lightweight backing services (`docker/compose.yaml`): **PostgreSQL 19** + **Mailpit** (local SMTP sink with web UI) + **OpenLDAP** (auto-seeded with `example.ldif`) + **Local OCI Registry**:
- `cargo test --workspace --tests` (`sqlx::test` spins up an isolated ephemeral database per test automatically):
  - Full 6-role **RBAC Matrix** across all 130+ endpoints.
  - `AdmissionReview v1` webhook tests (`containers`, `initContainers`, `ephemeralContainers`, <50 ms p99).
  - Multi-worker `scan_jobs` `SKIP LOCKED` concurrency & retry tests.
  - Real **OpenLDAP 14-field** login & group-override precedence tests.
  - Real **Mailpit** SMTP email delivery tests (password reset, activation, temp exception alerts, throttled Falco alerts).
  - Real **Local OCI Registry** tests for `m9-trawler listen`, `m9-trawler scan` (exit codes `0`/`2`/`1`), and `m9-trawler k8s-scan`.
  - Streaming 50k-row CSV export peak-memory test & 24-gauge Prometheus snapshot test.

### Loop 3 — Single-Cluster Full E2E & Docs Loop (~2–3 minutes · `kind` or `k3d` on K8s `1.38`)
```powershell
.\rewrite\tests\k8s-matrix\run-matrix.ps1 -Versions "1.38" -Tiers "unit,integration,e2e"
```
1. Builds `m9sweeper/dash:local` & `m9sweeper/trawler:local` (`distroless`, runs `trivy image --exit-code 1 --severity HIGH,CRITICAL`).
2. Boots an ephemeral K8s `1.38` cluster with local OCI registry and enforces `pod-security.kubernetes.io/enforce: restricted` on `m9sweeper-system`.
3. Runs `cargo test -p m9-dash --test k8s_integration -- --ignored` directly against the live K8s `1.38` API server (`TokenRequest`, `SelfSubjectAccessReview`, paginated scrape, live webhook `v1`, Gatekeeper `v3.24` `v1` CRUD & Rego sync, `ValidatingAdmissionPolicy v1`, PSS `restricted` dry-run).
4. Runs `helm install --wait` + `helm upgrade --wait` (verifying `lookup` webhook cert preservation) + `charts/trivy-k8s` & `charts/kube-bench` Job runs.
5. Executes all **38 Playwright E2E specs** against the live cluster (supports `--ui` / `--headed` for local debugging and emits HTML trace reports on failure).
6. Optionally runs `m9-dash cli demo:seed` + `docs/scripts/capture-docs.ts` to regenerate light/dark `/docs` screenshots.

### Loop 4 — Full 5-Version Kubernetes Certification Matrix (~5–8 minutes on 128 GB RAM)
```powershell
.\rewrite\tests\k8s-matrix\run-matrix.ps1 -Versions "1.34,1.35,1.36,1.37,1.38" -Tiers "unit,integration,e2e" -Parallel 2
```
- Because this workstation has **128 GB RAM & 16 threads**, running `-Parallel 2` executes **2 Kubernetes versions side-by-side** (each isolated with its own kubeconfig context & local port range):
  - `v1.34` (`k3d` / `kind` + NGINX Ingress + External Postgres + Gatekeeper `v3.24` + `cert-manager` webhook TLS + OpenLDAP + Local Registry)
  - `v1.35` (`k3d` + Traefik Ingress + Bundled Postgres + Falco Bulkhead mode)
  - `v1.36` (`k3d` + Gateway API `HTTPRoute` + Bundled Postgres)
  - `v1.37` (`k3d` + Istio `VirtualService`/`PeerAuthentication` + Bundled Postgres)
  - `v1.38` (`kind` + ClusterIP/Ingress + Bundled Postgres + Gatekeeper `v3.24` + `lookup` self-signed webhook TLS + full 38 Playwright E2E + `charts/trivy-k8s` + `charts/kube-bench`)

---

## 5. Platform-Specific Notes (Windows + WSL2)

- **Falco eBPF Kernel Driver:** Falco's webhook ingestion, signature hashing, rule engine (`ignore`/`silence`/`email`), throttled Mailpit email alerts, bulkhead routing, and UI are **100% tested locally** via realistic Falco v0.45 JSON webhook payloads. Full live Falco kernel-module/modern-eBPF DaemonSet testing requires a Linux kernel with BTF (runs automatically on Linux GitHub Actions runners, or locally inside a lightweight Hyper-V Ubuntu 24.04 VM on `E:\`).
- **Static Linux `musl` Container Builds:** Executed inside `docker/Dockerfile.dash` and `docker/Dockerfile.trawler` using BuildKit (`--mount=type=cache,target=/usr/local/cargo/registry` and `target=/app/target`) so incremental Linux container rebuilds on Windows take **~10–20 seconds** instead of recompiling from scratch.
- **Line Endings:** Enforce LF (`eol=lf`) for `.sh`, `migrations/*.sql`, and `charts/**` via `/rewrite/.gitattributes` so shell scripts and Helm templates never fail inside Linux containers due to Windows CRLF.
