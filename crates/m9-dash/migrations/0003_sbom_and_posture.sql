-- m9sweeper v2 CycloneDX SBOM inventory + Kubernetes RBAC & PSA posture audit (PostgreSQL 15-19)

CREATE TABLE IF NOT EXISTS image_sboms (
    id              BIGSERIAL PRIMARY KEY,
    image_id        BIGINT NOT NULL UNIQUE REFERENCES images(id) ON DELETE CASCADE,
    format          TEXT NOT NULL DEFAULT 'cyclonedx',
    spec_version    TEXT NOT NULL DEFAULT '1.5',
    component_count INTEGER NOT NULL DEFAULT 0,
    raw_sbom        JSONB NOT NULL DEFAULT '{}'::jsonb,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    updated_at      TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE IF NOT EXISTS image_sbom_components (
    id              BIGSERIAL PRIMARY KEY,
    image_id        BIGINT NOT NULL REFERENCES images(id) ON DELETE CASCADE,
    sbom_id         BIGINT NOT NULL REFERENCES image_sboms(id) ON DELETE CASCADE,
    name            TEXT NOT NULL,
    version         TEXT NOT NULL DEFAULT '',
    purl            TEXT NOT NULL DEFAULT '',
    component_type  TEXT NOT NULL DEFAULT 'library',
    license         TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_sbom_components_name_ver
    ON image_sbom_components (LOWER(name), version);
CREATE INDEX IF NOT EXISTS idx_sbom_components_image_id
    ON image_sbom_components (image_id);
CREATE INDEX IF NOT EXISTS idx_sbom_components_sbom_id
    ON image_sbom_components (sbom_id);

CREATE TABLE IF NOT EXISTS cluster_posture_findings (
    id             BIGSERIAL PRIMARY KEY,
    cluster_id     BIGINT NOT NULL REFERENCES clusters(id) ON DELETE CASCADE,
    category       TEXT NOT NULL CHECK (category IN ('rbac', 'psa')),
    severity       TEXT NOT NULL CHECK (severity IN ('CRITICAL', 'HIGH', 'MEDIUM', 'LOW')),
    resource_kind  TEXT NOT NULL,
    resource_name  TEXT NOT NULL,
    namespace      TEXT NOT NULL DEFAULT '',
    message        TEXT NOT NULL,
    remediation    TEXT NOT NULL DEFAULT '',
    created_at     TIMESTAMPTZ NOT NULL DEFAULT NOW()
);
CREATE INDEX IF NOT EXISTS idx_posture_findings_cluster_cat_sev
    ON cluster_posture_findings (cluster_id, category, severity);
