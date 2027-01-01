# 02 — Database Schema Specification (PostgreSQL 15–19 + SQLx)

> **Scope:** Complete relational data model, PostgreSQL DDL for `migrations/0001_initial_schema.sql`, indexes, transactional `scan_jobs` queue (`SKIP LOCKED`), advisory lock registry, retention policies, and v1→v2 data migration guide.

---

## 1. Schema Design Conventions

1. **Squashed Baseline:** All 125 legacy Knex migrations are consolidated into a single clean, strongly typed SQLx migration (`crates/m9-dash/migrations/0001_initial_schema.sql`).
2. **Identifiers:** `BIGSERIAL PRIMARY KEY` for standard domain entities; `UUID PRIMARY KEY DEFAULT gen_random_uuid()` for `scan_jobs` and `files`.
3. **Timestamps:** Strictly `TIMESTAMPTZ NOT NULL DEFAULT NOW()` (eliminating v1's mix of `BIGINT` epoch milliseconds, `BIGINT` epoch seconds, and naive `TIMESTAMP`). API serializers emit ISO-8601 RFC 3339 strings.
4. **Soft Deletes:** `deleted_at TIMESTAMPTZ NULL` on user-managed entities (`users`, `api_keys`, `cluster_group`, `clusters`, `docker_registries`, `images`, `policies`, `scanners`, `exceptions`, `comments`, `tags`, `falco_rules`, `kube_bench`, `kube_hunter`, `files`). Partial unique indexes (`WHERE deleted_at IS NULL`) allow recreating deleted names cleanly.
5. **Encrypted Columns:** Columns suffixed `_encrypted` store `TEXT` formatted as `v1:<base64-nonce>:<base64-ciphertext>` (XChaCha20-Poly1305).
6. **JSONB:** Structured flexible payloads (`vulnerability_settings`, `raw`, `extra_data`, `results_json`, `data`) use `JSONB` (never raw `TEXT`) for indexing and validation.

---

## 2. Complete PostgreSQL DDL (`0001_initial_schema.sql`)

### 2.1 Files, Settings & Audit Logs

```sql
CREATE EXTENSION IF NOT EXISTS pgcrypto;

CREATE TABLE files (
    id                UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    display_filename  TEXT NOT NULL,
    saved_filename    TEXT NOT NULL,
    mime_type         TEXT NOT NULL,
    byte_size         BIGINT NOT NULL DEFAULT 0,
    storage_provider  TEXT NOT NULL CHECK (storage_provider IN ('local', 's3')),
    created_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at        TIMESTAMPTZ
);

CREATE TABLE app_settings (
    id          BIGSERIAL PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE,
    value       TEXT NOT NULL DEFAULT '',
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
```

### 2.2 Identity, Auth, RBAC & API Keys

```sql
CREATE TABLE users (
    id              BIGSERIAL PRIMARY KEY,
    first_name      TEXT NOT NULL DEFAULT '',
    last_name       TEXT NOT NULL DEFAULT '',
    email           TEXT NOT NULL,
    phone           TEXT NOT NULL DEFAULT '',
    password_hash   TEXT,
    is_active       BOOLEAN NOT NULL DEFAULT TRUE,
    source_system   TEXT NOT NULL DEFAULT 'local' CHECK (source_system IN ('local', 'ldap', 'oauth2', 'oidc')),
    avatar_file_id  UUID REFERENCES files(id) ON DELETE SET NULL,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at      TIMESTAMPTZ
);
CREATE UNIQUE INDEX idx_users_email_active ON users (LOWER(email)) WHERE deleted_at IS NULL;

CREATE TABLE authority_levels (
    id    SMALLINT PRIMARY KEY,
    type  TEXT NOT NULL UNIQUE
);

-- Seeded authority levels:
-- 1: SUPER_ADMIN, 2: ADMIN, 3: READ_ONLY, 4: TRAWLER, 5: FALCO, 6: KUBE_BENCH, 7: KUBE_HUNTER
INSERT INTO authority_levels (id, type) VALUES
    (1, 'SUPER_ADMIN'),
    (2, 'ADMIN'),
    (3, 'READ_ONLY'),
    (4, 'TRAWLER'),
    (5, 'FALCO'),
    (6, 'KUBE_BENCH'),
    (7, 'KUBE_HUNTER');

CREATE TABLE user_authorities (
    user_id       BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    authority_id  SMALLINT NOT NULL REFERENCES authority_levels(id) ON DELETE RESTRICT,
    active        BOOLEAN NOT NULL DEFAULT TRUE,
    PRIMARY KEY (user_id, authority_id)
);

CREATE TABLE external_auth_config (
    id                     BIGSERIAL PRIMARY KEY,
    auth_name              TEXT NOT NULL,
    auth_type              TEXT NOT NULL CHECK (auth_type IN ('OAUTH2', 'OIDC', 'LDAP')),
    provider_type          TEXT NOT NULL CHECK (provider_type IN ('GOOGLE', 'AZURE', 'GENERIC_OIDC', 'LDAP')),
    auth_config_encrypted  TEXT NOT NULL,
    is_active              BOOLEAN NOT NULL DEFAULT TRUE,
    is_redirectable        BOOLEAN NOT NULL DEFAULT TRUE,
    in_site_claim          BOOLEAN NOT NULL DEFAULT FALSE,
    created_at             TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at             TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at             TIMESTAMPTZ
);

CREATE TABLE sessions (
    id            UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id       BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash    TEXT NOT NULL UNIQUE, -- SHA-256 hex of 256-bit random cookie token
    expires_at    TIMESTAMPTZ NOT NULL,
    revoked_at    TIMESTAMPTZ,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_sessions_user_active ON sessions (user_id, expires_at) WHERE revoked_at IS NULL;

CREATE TABLE password_resets (
    id          BIGSERIAL PRIMARY KEY,
    user_id     BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    token_hash  TEXT NOT NULL UNIQUE,
    purpose     TEXT NOT NULL CHECK (purpose IN ('reset', 'activate')),
    expires_at  TIMESTAMPTZ NOT NULL,
    used_at     TIMESTAMPTZ,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_password_resets_user ON password_resets (user_id, expires_at);

CREATE TABLE api_keys (
    id          BIGSERIAL PRIMARY KEY,
    name        TEXT NOT NULL,
    key_prefix  TEXT NOT NULL UNIQUE, -- e.g. 'm9s_a1b2c3d4' for fast lookup + UI display
    key_hash    TEXT NOT NULL,        -- SHA-256 hex of full secret token (verified constant-time)
    user_id     BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    is_active   BOOLEAN NOT NULL DEFAULT TRUE,
    last_used_at TIMESTAMPTZ,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at  TIMESTAMPTZ
);
CREATE INDEX idx_api_keys_user ON api_keys (user_id) WHERE deleted_at IS NULL;

CREATE TABLE audit_logs (
    id           BIGSERIAL PRIMARY KEY,
    entity_type  TEXT NOT NULL,
    entity_id    BIGINT,
    event_type   TEXT NOT NULL CHECK (event_type IN ('create', 'update', 'delete')),
    data         JSONB NOT NULL DEFAULT '{}'::jsonb,
    user_id      BIGINT REFERENCES users(id) ON DELETE SET NULL,
    created_at   TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_audit_logs_entity ON audit_logs (entity_type, entity_id, created_at DESC);
CREATE INDEX idx_audit_logs_created ON audit_logs (created_at DESC);
```

### 2.3 Clusters, Workloads & Historical Snapshots

```sql
CREATE TABLE cluster_group (
    id          BIGSERIAL PRIMARY KEY,
    name        TEXT NOT NULL,
    user_id     BIGINT REFERENCES users(id) ON DELETE SET NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at  TIMESTAMPTZ
);
CREATE UNIQUE INDEX idx_cluster_group_name ON cluster_group (LOWER(name)) WHERE deleted_at IS NULL;

CREATE TABLE clusters (
    id                                   BIGSERIAL PRIMARY KEY,
    name                                 TEXT NOT NULL,
    group_id                             BIGINT NOT NULL REFERENCES cluster_group(id) ON DELETE RESTRICT,
    ip_address                           TEXT NOT NULL DEFAULT '',
    port                                 TEXT NOT NULL DEFAULT '',
    context                              TEXT NOT NULL DEFAULT '',
    kube_config_encrypted                TEXT,
    tags                                 JSONB NOT NULL DEFAULT '[]'::jsonb,
    grace_period_days                    INTEGER NOT NULL DEFAULT 0,
    is_enforcement_enabled               BOOLEAN NOT NULL DEFAULT FALSE,
    is_image_scanning_enforcement_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    last_scanned_at                      TIMESTAMPTZ,
    created_at                           TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at                           TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at                           TIMESTAMPTZ
);
CREATE UNIQUE INDEX idx_clusters_name ON clusters (LOWER(name)) WHERE deleted_at IS NULL;
CREATE INDEX idx_clusters_group ON clusters (group_id) WHERE deleted_at IS NULL;

CREATE TABLE cluster_events (
    id               BIGSERIAL PRIMARY KEY,
    cluster_id       BIGINT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    organization_id  BIGINT NOT NULL DEFAULT 1,
    entity_type      TEXT NOT NULL,
    entity_id        BIGINT,
    level            TEXT NOT NULL DEFAULT 'info' CHECK (level IN ('info', 'warn', 'error')),
    type             TEXT NOT NULL,
    description      TEXT NOT NULL DEFAULT '',
    data             JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_cluster_events_cluster_time ON cluster_events (cluster_id, created_at DESC);

CREATE TABLE kubernetes_namespaces (
    id                  BIGSERIAL PRIMARY KEY,
    cluster_id          BIGINT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    name                TEXT NOT NULL,
    k8s_uid             TEXT NOT NULL DEFAULT '',
    compliant           BOOLEAN NOT NULL DEFAULT FALSE,
    creation_timestamp  TIMESTAMPTZ,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (cluster_id, name)
);

CREATE TABLE kubernetes_deployments (
    id                  BIGSERIAL PRIMARY KEY,
    cluster_id          BIGINT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    namespace           TEXT NOT NULL,
    name                TEXT NOT NULL,
    k8s_uid             TEXT NOT NULL DEFAULT '',
    compliant           BOOLEAN NOT NULL DEFAULT FALSE,
    creation_timestamp  TIMESTAMPTZ,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (cluster_id, namespace, name)
);

CREATE TABLE kubernetes_pods (
    id                  BIGSERIAL PRIMARY KEY,
    cluster_id          BIGINT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    namespace           TEXT NOT NULL,
    name                TEXT NOT NULL,
    pod_uid             TEXT NOT NULL DEFAULT '',
    pod_status          TEXT NOT NULL DEFAULT '',
    compliant           BOOLEAN NOT NULL DEFAULT FALSE,
    creation_timestamp  TIMESTAMPTZ,
    saved_date          DATE NOT NULL DEFAULT CURRENT_DATE,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (cluster_id, namespace, name)
);
CREATE INDEX idx_k8s_pods_cluster_ns ON kubernetes_pods (cluster_id, namespace);
```

### 2.4 Registries, Images, Scans, `scan_jobs` Queue, Policies & Exceptions

```sql
CREATE TABLE docker_registries (
    id                      BIGSERIAL PRIMARY KEY,
    name                    TEXT NOT NULL,
    hostname                TEXT NOT NULL,
    login_required          BOOLEAN NOT NULL DEFAULT FALSE,
    username                TEXT NOT NULL DEFAULT '',
    password_encrypted      TEXT,
    auth_type               TEXT NOT NULL DEFAULT 'NONE' CHECK (auth_type IN ('NONE', 'BASIC', 'ACR', 'GCR', 'AZCR')),
    auth_details_encrypted  TEXT,
    created_at              TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at              TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at              TIMESTAMPTZ
);
CREATE UNIQUE INDEX idx_docker_registries_hostname ON docker_registries (LOWER(hostname)) WHERE deleted_at IS NULL;

CREATE TABLE docker_registry_aliases (
    id                  BIGSERIAL PRIMARY KEY,
    docker_registry_id  BIGINT NOT NULL REFERENCES docker_registries(id) ON DELETE CASCADE,
    alias               TEXT NOT NULL,
    UNIQUE (docker_registry_id, alias)
);
CREATE INDEX idx_docker_registry_aliases_alias ON docker_registry_aliases (LOWER(alias));

CREATE TABLE images (
    id                  BIGSERIAL PRIMARY KEY,
    cluster_id          BIGINT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    docker_image_id     TEXT NOT NULL DEFAULT '',
    url                 TEXT NOT NULL, -- registry host e.g. docker.io, ghcr.io
    name                TEXT NOT NULL, -- repo path e.g. library/nginx
    tag                 TEXT NOT NULL DEFAULT 'latest',
    summary             TEXT NOT NULL DEFAULT '',
    running_in_cluster  BOOLEAN NOT NULL DEFAULT FALSE,
    critical_issues     INTEGER NOT NULL DEFAULT 0,
    major_issues        INTEGER NOT NULL DEFAULT 0,
    medium_issues       INTEGER NOT NULL DEFAULT 0,
    low_issues          INTEGER NOT NULL DEFAULT 0,
    negligible_issues   INTEGER NOT NULL DEFAULT 0,
    last_scanned        TIMESTAMPTZ,
    scan_queued         BOOLEAN NOT NULL DEFAULT FALSE,
    created_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at          TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at          TIMESTAMPTZ
);
CREATE UNIQUE INDEX idx_images_unique_ref ON images (cluster_id, LOWER(url), name, tag) WHERE deleted_at IS NULL;
CREATE INDEX idx_images_cluster_running ON images (cluster_id, running_in_cluster) WHERE deleted_at IS NULL;
CREATE INDEX idx_images_hash ON images (cluster_id, docker_image_id) WHERE docker_image_id <> '' AND deleted_at IS NULL;

CREATE TABLE kubernetes_images (
    id          BIGSERIAL PRIMARY KEY,
    cluster_id  BIGINT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    image_id    BIGINT REFERENCES images(id) ON DELETE SET NULL,
    namespace   TEXT NOT NULL,
    name        TEXT NOT NULL,
    image       TEXT NOT NULL,
    image_hash  TEXT NOT NULL DEFAULT '',
    compliant   BOOLEAN NOT NULL DEFAULT FALSE,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_k8s_images_cluster_ns ON kubernetes_images (cluster_id, namespace);

CREATE TABLE pod_images (
    pod_id          BIGINT NOT NULL REFERENCES kubernetes_pods(id) ON DELETE CASCADE,
    image_id        BIGINT NOT NULL REFERENCES images(id) ON DELETE CASCADE,
    container_name  TEXT NOT NULL DEFAULT '',
    container_type  TEXT NOT NULL DEFAULT 'container' CHECK (container_type IN ('container', 'init', 'ephemeral')),
    PRIMARY KEY (pod_id, image_id, container_name)
);

-- Historical daily snapshots
CREATE TABLE history_kubernetes_clusters (
    id          BIGSERIAL PRIMARY KEY,
    cluster_id  BIGINT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    saved_date  DATE NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    UNIQUE (cluster_id, saved_date)
);

CREATE TABLE history_kubernetes_namespaces (
    id          BIGSERIAL PRIMARY KEY,
    cluster_id  BIGINT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    name        TEXT NOT NULL,
    compliant   BOOLEAN NOT NULL DEFAULT FALSE,
    saved_date  DATE NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_hist_ns_cluster_date ON history_kubernetes_namespaces (cluster_id, saved_date);

CREATE TABLE history_kubernetes_deployments (
    id          BIGSERIAL PRIMARY KEY,
    cluster_id  BIGINT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    namespace   TEXT NOT NULL,
    name        TEXT NOT NULL,
    compliant   BOOLEAN NOT NULL DEFAULT FALSE,
    saved_date  DATE NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_hist_dep_cluster_date ON history_kubernetes_deployments (cluster_id, saved_date);

CREATE TABLE history_kubernetes_pods (
    id          BIGSERIAL PRIMARY KEY,
    cluster_id  BIGINT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    namespace   TEXT NOT NULL,
    name        TEXT NOT NULL,
    pod_uid     TEXT NOT NULL DEFAULT '',
    pod_status  TEXT NOT NULL DEFAULT '',
    compliant   BOOLEAN NOT NULL DEFAULT FALSE,
    saved_date  DATE NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_hist_pods_cluster_date ON history_kubernetes_pods (cluster_id, saved_date);

CREATE TABLE history_kubernetes_images (
    id          BIGSERIAL PRIMARY KEY,
    cluster_id  BIGINT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    image_id    BIGINT REFERENCES images(id) ON DELETE SET NULL,
    namespace   TEXT NOT NULL,
    name        TEXT NOT NULL,
    image_hash  TEXT NOT NULL DEFAULT '',
    compliant   BOOLEAN NOT NULL DEFAULT FALSE,
    saved_date  DATE NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_hist_imgs_cluster_date ON history_kubernetes_images (cluster_id, saved_date);

CREATE TABLE history_pod_images (
    history_pod_id  BIGINT NOT NULL REFERENCES history_kubernetes_pods(id) ON DELETE CASCADE,
    image_id        BIGINT NOT NULL REFERENCES images(id) ON DELETE CASCADE,
    container_type  TEXT NOT NULL DEFAULT 'container',
    PRIMARY KEY (history_pod_id, image_id)
);

CREATE TABLE policies (
    id                        BIGSERIAL PRIMARY KEY,
    name                      TEXT NOT NULL,
    description               TEXT NOT NULL DEFAULT '',
    new_scan_grace_period     INTEGER NOT NULL DEFAULT 0,
    rescan_grace_period       INTEGER NOT NULL DEFAULT 7, -- days before rescan
    temp_exception_enabled    BOOLEAN NOT NULL DEFAULT FALSE, -- auto-create temp exceptions on newly discovered CVEs
    temp_exception_days       INTEGER NOT NULL DEFAULT 7,
    enabled                   BOOLEAN NOT NULL DEFAULT TRUE,
    enforcement               BOOLEAN NOT NULL DEFAULT TRUE,
    relevant_for_all_clusters BOOLEAN NOT NULL DEFAULT FALSE,
    created_at                TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at                TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at                TIMESTAMPTZ
);
CREATE UNIQUE INDEX idx_policies_name ON policies (LOWER(name)) WHERE deleted_at IS NULL;

CREATE TABLE policy_cluster (
    policy_id   BIGINT NOT NULL REFERENCES policies(id) ON DELETE CASCADE,
    cluster_id  BIGINT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    active      BOOLEAN NOT NULL DEFAULT TRUE,
    PRIMARY KEY (policy_id, cluster_id)
);

CREATE TABLE scanners (
    id                      BIGSERIAL PRIMARY KEY,
    name                    TEXT NOT NULL,
    type                    TEXT NOT NULL DEFAULT 'TRIVY' CHECK (type IN ('TRIVY')),
    description             TEXT NOT NULL DEFAULT '',
    enabled                 BOOLEAN NOT NULL DEFAULT TRUE,
    required                BOOLEAN NOT NULL DEFAULT TRUE,
    policy_id               BIGINT NOT NULL REFERENCES policies(id) ON DELETE CASCADE,
    vulnerability_settings  JSONB NOT NULL DEFAULT '{
        "fixableCritical": 0, "unFixableCritical": 0,
        "fixableMajor": 0,    "unFixableMajor": 0,
        "fixableNormal": 100, "unFixableNormal": 100,
        "fixableLow": 100,    "unFixableLow": 100,
        "fixableNegligible": 100, "unFixableNegligible": 100
    }'::jsonb,
    created_at              TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at              TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at              TIMESTAMPTZ
);
CREATE INDEX idx_scanners_policy ON scanners (policy_id) WHERE deleted_at IS NULL;

CREATE TABLE image_scan_results (
    id                 BIGSERIAL PRIMARY KEY,
    image_id           BIGINT NOT NULL REFERENCES images(id) ON DELETE CASCADE,
    policy_id          BIGINT REFERENCES policies(id) ON DELETE SET NULL,
    scanner_id         BIGINT REFERENCES scanners(id) ON DELETE SET NULL,
    policy_status      BOOLEAN NOT NULL DEFAULT FALSE,
    summary            TEXT NOT NULL DEFAULT '',
    encounter_error    BOOLEAN NOT NULL DEFAULT FALSE,
    critical_issues    INTEGER NOT NULL DEFAULT 0,
    major_issues       INTEGER NOT NULL DEFAULT 0,
    medium_issues      INTEGER NOT NULL DEFAULT 0,
    low_issues         INTEGER NOT NULL DEFAULT 0,
    negligible_issues  INTEGER NOT NULL DEFAULT 0,
    started_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    finished_at        TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    created_at         TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_scan_results_image_policy_time ON image_scan_results (image_id, policy_id, created_at DESC);

CREATE TABLE image_scan_results_issues (
    id                     BIGSERIAL PRIMARY KEY,
    image_results_id       BIGINT NOT NULL REFERENCES image_scan_results(id) ON DELETE CASCADE,
    scanner_id             BIGINT REFERENCES scanners(id) ON DELETE SET NULL,
    name                   TEXT NOT NULL DEFAULT '',     -- Title / Summary
    type                   TEXT NOT NULL DEFAULT '',     -- CVE Identifier (e.g. CVE-2026-1234)
    severity               TEXT NOT NULL CHECK (severity IN ('CRITICAL', 'HIGH', 'MEDIUM', 'LOW', 'NEGLIGIBLE')),
    is_compliant           BOOLEAN NOT NULL DEFAULT FALSE,
    is_fixable             BOOLEAN NOT NULL DEFAULT FALSE,
    was_fixed              BOOLEAN NOT NULL DEFAULT FALSE,
    package_name           TEXT NOT NULL DEFAULT '',
    installed_version      TEXT NOT NULL DEFAULT '',
    fixed_version          TEXT NOT NULL DEFAULT '',
    vulnerability_desc_url TEXT NOT NULL DEFAULT '',
    description            TEXT NOT NULL DEFAULT '',
    extra_data             JSONB NOT NULL DEFAULT '{}'::jsonb
);
CREATE INDEX idx_scan_issues_result_sev ON image_scan_results_issues (image_results_id, severity);
CREATE INDEX idx_scan_issues_cve ON image_scan_results_issues (type);

-- Transactional Scan Job Queue (Replaces RabbitMQ)
CREATE TABLE scan_jobs (
    id            UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    cluster_id    BIGINT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    image_id      BIGINT NOT NULL REFERENCES images(id) ON DELETE CASCADE,
    payload       JSONB NOT NULL,
    status        TEXT NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'running', 'completed', 'failed', 'dead_letter')),
    priority      SMALLINT NOT NULL DEFAULT 0, -- higher = scan sooner (e.g. webhook-triggered = 10)
    attempts      SMALLINT NOT NULL DEFAULT 0,
    max_attempts  SMALLINT NOT NULL DEFAULT 3,
    worker_id     TEXT,
    locked_until  TIMESTAMPTZ,
    next_run_at   TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    last_error    TEXT,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_scan_jobs_claimable ON scan_jobs (priority DESC, next_run_at ASC)
    WHERE status IN ('queued', 'failed');
CREATE INDEX idx_scan_jobs_stale_locks ON scan_jobs (locked_until)
    WHERE status = 'running';
CREATE UNIQUE INDEX idx_scan_jobs_active_dedupe ON scan_jobs (cluster_id, image_id)
    WHERE status IN ('queued', 'running');

CREATE TABLE exceptions (
    id                 BIGSERIAL PRIMARY KEY,
    title              TEXT NOT NULL,
    reason             TEXT NOT NULL DEFAULT '',
    exception_type     TEXT NOT NULL DEFAULT 'policy' CHECK (exception_type IN ('policy', 'override', 'gatekeeper')),
    start_date         DATE NOT NULL,
    end_date           DATE,
    status             TEXT NOT NULL DEFAULT 'review' CHECK (status IN ('active', 'inactive', 'review')),
    scanner_id         BIGINT REFERENCES scanners(id) ON DELETE SET NULL,
    image_match        TEXT NOT NULL DEFAULT '%',
    issue_identifier   TEXT NOT NULL DEFAULT '',
    is_temp_exception  BOOLEAN NOT NULL DEFAULT FALSE,
    alt_severity       TEXT CHECK (alt_severity IS NULL OR alt_severity IN ('CRITICAL', 'HIGH', 'MEDIUM', 'LOW', 'NEGLIGIBLE')),
    created_by         BIGINT REFERENCES users(id) ON DELETE SET NULL,
    created_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at         TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at         TIMESTAMPTZ
);
CREATE INDEX idx_exceptions_status_dates ON exceptions (status, start_date, end_date) WHERE deleted_at IS NULL;

CREATE TABLE exceptions_clusters (
    exception_id  BIGINT NOT NULL REFERENCES exceptions(id) ON DELETE CASCADE,
    cluster_id    BIGINT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    PRIMARY KEY (exception_id, cluster_id)
);

CREATE TABLE exceptions_kubernetes_namespaces (
    exception_id    BIGINT NOT NULL REFERENCES exceptions(id) ON DELETE CASCADE,
    namespace_name  TEXT NOT NULL,
    PRIMARY KEY (exception_id, namespace_name)
);

CREATE TABLE exceptions_policies (
    exception_id  BIGINT NOT NULL REFERENCES exceptions(id) ON DELETE CASCADE,
    policy_id     BIGINT NOT NULL REFERENCES policies(id) ON DELETE CASCADE,
    PRIMARY KEY (exception_id, policy_id)
);

CREATE TABLE comments (
    id            BIGSERIAL PRIMARY KEY,
    exception_id  BIGINT NOT NULL REFERENCES exceptions(id) ON DELETE CASCADE,
    user_id       BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    content       TEXT NOT NULL,
    created_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at    TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at    TIMESTAMPTZ
);
CREATE INDEX idx_comments_exception ON comments (exception_id, created_at ASC) WHERE deleted_at IS NULL;

CREATE TABLE tags (
    id          BIGSERIAL PRIMARY KEY,
    cluster_id  BIGINT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    group_id    BIGINT REFERENCES cluster_group(id) ON DELETE SET NULL,
    name        TEXT NOT NULL,
    created_at  TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at  TIMESTAMPTZ
);
CREATE UNIQUE INDEX idx_tags_cluster_name ON tags (cluster_id, LOWER(name)) WHERE deleted_at IS NULL;
```

### 2.5 Falco, kube-bench & kube-hunter / Cluster Security Tables

```sql
CREATE TABLE project_falco_logs (
    id                        BIGSERIAL PRIMARY KEY,
    cluster_id                BIGINT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    calendar_date             DATE NOT NULL DEFAULT CURRENT_DATE,
    event_timestamp           TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    rule                      TEXT NOT NULL DEFAULT '',
    namespace                 TEXT NOT NULL DEFAULT '',
    image                     TEXT NOT NULL DEFAULT '',
    container                 TEXT NOT NULL DEFAULT '',
    level                     TEXT NOT NULL DEFAULT '', -- Emergency, Alert, Critical, Error, Warning, Notice, Informational, Debug
    message                   TEXT NOT NULL DEFAULT '',
    raw                       JSONB NOT NULL DEFAULT '{}'::jsonb,
    anomaly_signature         TEXT NOT NULL, -- SHA-256 hex of cluster_id|rule|namespace|image
    anomaly_signature_global  TEXT NOT NULL, -- SHA-256 hex of rule|image
    created_at                TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_falco_cluster_ts ON project_falco_logs (cluster_id, event_timestamp DESC);
CREATE INDEX idx_falco_signature ON project_falco_logs (cluster_id, anomaly_signature, calendar_date DESC);

CREATE TABLE falco_settings (
    id                         BIGSERIAL PRIMARY KEY,
    cluster_id                 BIGINT NOT NULL UNIQUE REFERENCES clusters(id) ON DELETE CASCADE,
    send_notification_anomaly  BOOLEAN NOT NULL DEFAULT FALSE,
    anomaly_frequency_days     INTEGER NOT NULL DEFAULT 1,
    weekday                    TEXT NOT NULL DEFAULT '',
    who_to_notify              TEXT NOT NULL DEFAULT 'allAdmin' CHECK (who_to_notify IN ('allAdmin', 'custom')),
    email_list                 TEXT NOT NULL DEFAULT '',
    severity_level             JSONB NOT NULL DEFAULT '["Emergency","Alert","Critical"]'::jsonb,
    created_at                 TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at                 TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE falco_rules (
    id              BIGSERIAL PRIMARY KEY,
    action          TEXT NOT NULL CHECK (action IN ('silence', 'ignore', 'email')),
    falco_rule      TEXT NOT NULL,
    image           TEXT NOT NULL DEFAULT '',
    all_clusters    BOOLEAN NOT NULL DEFAULT FALSE,
    all_namespaces  BOOLEAN NOT NULL DEFAULT FALSE,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at      TIMESTAMPTZ
);

CREATE TABLE falco_rules_cluster (
    falco_rule_id  BIGINT NOT NULL REFERENCES falco_rules(id) ON DELETE CASCADE,
    cluster_id     BIGINT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    PRIMARY KEY (falco_rule_id, cluster_id)
);

CREATE TABLE falco_rules_namespace (
    falco_rule_id  BIGINT NOT NULL REFERENCES falco_rules(id) ON DELETE CASCADE,
    namespace      TEXT NOT NULL,
    PRIMARY KEY (falco_rule_id, namespace)
);

CREATE TABLE falco_email (
    id                 BIGSERIAL PRIMARY KEY,
    cluster_id         BIGINT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    anomaly_signature  TEXT NOT NULL,
    sent_at            TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX idx_falco_email_lookup ON falco_email (cluster_id, anomaly_signature, sent_at DESC);

CREATE TABLE kube_bench (
    id               BIGSERIAL PRIMARY KEY,
    cluster_id       BIGINT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    results_json     JSONB NOT NULL,
    results_summary  JSONB NOT NULL, -- { total_pass, total_fail, total_warn, total_info }
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at       TIMESTAMPTZ
);
CREATE INDEX idx_kube_bench_cluster_time ON kube_bench (cluster_id, created_at DESC) WHERE deleted_at IS NULL;

CREATE TABLE kube_hunter (
    id               BIGSERIAL PRIMARY KEY,
    cluster_id       BIGINT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    uuid             TEXT NOT NULL DEFAULT '',
    nodes            JSONB NOT NULL DEFAULT '[]'::jsonb,
    services         JSONB NOT NULL DEFAULT '[]'::jsonb,
    vulnerabilities  JSONB NOT NULL DEFAULT '[]'::jsonb,
    created_at       TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    deleted_at       TIMESTAMPTZ
);
CREATE INDEX idx_kube_hunter_cluster_time ON kube_hunter (cluster_id, created_at DESC) WHERE deleted_at IS NULL;
```

---

## 3. Transactional Queue & Advisory Lock Mechanics

### 3.1 Atomic Job Claim Query (`POST /api/trawler/jobs/claim`)
```sql
WITH next_job AS (
    SELECT id
    FROM scan_jobs
    WHERE (
        (status IN ('queued', 'failed') AND next_run_at <= NOW())
        OR (status = 'running' AND locked_until < NOW())
    )
    ORDER BY priority DESC, next_run_at ASC
    LIMIT 1
    FOR UPDATE SKIP LOCKED
)
UPDATE scan_jobs j
SET status = 'running',
    worker_id = $1,
    attempts = j.attempts + 1,
    locked_until = NOW() + INTERVAL '5 minutes',
    updated_at = NOW()
FROM next_job
WHERE j.id = next_job.id
RETURNING j.*;
```
- **Deduplication:** `idx_scan_jobs_active_dedupe` ensures concurrent cluster scrapes or webhook bursts never queue duplicate concurrent scans for the same `(cluster_id, image_id)`. Insert uses `ON CONFLICT DO NOTHING`.
- **Retry Backoff:** On failure, if `attempts < max_attempts`, set `status = 'failed'`, `next_run_at = NOW() + (INTERVAL '30 seconds' * POWER(2, attempts))`; otherwise mark `status = 'dead_letter'` and record a `cluster_events` error.

### 3.2 PostgreSQL Advisory Lock Registry (In-Process Cron)
When running multiple `m9-dash` replicas with in-process cron enabled, each scheduled job acquires a non-blocking session lock via `SELECT pg_try_advisory_lock($1)` before executing and releases on completion:

| Lock ID (`BIGINT`) | Scheduled Job |
|---|---|
| `900001` | `cluster:sync` |
| `900002` | `populate:kubernetes-history` |
| `900003` | `sync:exception-status` |
| `900004` | `sync:gatekeeper-exceptions` |
| `900005` | `retention:prune` |

---

## 4. Retention & v1 → v2 Migration Notes

- **Retention (`retention:prune`):** Configurable via env/Helm (`RETENTION_FALCO_DAYS=90`, `RETENTION_HISTORY_DAYS=365`, `RETENTION_AUDIT_DAYS=365`, `RETENTION_SCAN_JOBS_DAYS=14`). Deletes in bounded batches (`LIMIT 10000`) to prevent long table locks.
- **v1 → v2 Optional Data Migration CLI (`m9-dash cli migrate:from-v1 --source-url <v1_pg_url>`):**
  - Reads v1 tables, converts epoch-ms integers to `TIMESTAMPTZ`, encrypts plaintext kubeconfigs/registry secrets using `M9_ENCRYPTION_KEY`, hashes plaintext API keys (printing a rotation summary), preserves legacy bcrypt hashes for automatic Argon2id upgrade on next user login, and verifies row counts.
