-- m9sweeper v2 query index optimization migration (PostgreSQL 15-19)
-- Covers every hot-path WHERE / JOIN / ORDER BY predicate audited across m9-dash.

-- Falco rules hot-path lookup during high-throughput webhook ingestion
CREATE INDEX IF NOT EXISTS idx_falco_rules_action_rule
    ON falco_rules (action, falco_rule)
    WHERE deleted_at IS NULL;

-- Falco global time-ordered feed + retention pruning (without cluster_id filter)
CREATE INDEX IF NOT EXISTS idx_falco_event_timestamp
    ON project_falco_logs (event_timestamp DESC);

-- Falco cluster + case-insensitive priority filter ordered by timestamp
CREATE INDEX IF NOT EXISTS idx_falco_cluster_level_ts
    ON project_falco_logs (cluster_id, LOWER(level), event_timestamp DESC);

-- Cluster images listing (ORDER BY id DESC) and severity rankings (worst images / audit report)
CREATE INDEX IF NOT EXISTS idx_images_cluster_id_desc
    ON images (cluster_id, id DESC)
    WHERE deleted_at IS NULL;

CREATE INDEX IF NOT EXISTS idx_images_cluster_severity
    ON images (cluster_id, critical_issues DESC, major_issues DESC)
    WHERE deleted_at IS NULL;

CREATE INDEX IF NOT EXISTS idx_images_global_severity
    ON images (critical_issues DESC, major_issues DESC)
    WHERE deleted_at IS NULL;

-- Image scan history ordered by finished_at DESC (get_image_scan_detail)
CREATE INDEX IF NOT EXISTS idx_scan_results_image_finished
    ON image_scan_results (image_id, finished_at DESC);

-- Scan issue listing & CSV export ordered by id ASC per scan result
CREATE INDEX IF NOT EXISTS idx_scan_issues_result_id
    ON image_scan_results_issues (image_results_id, id ASC);

-- Audit logs filtered by user_id ordered by created_at DESC
CREATE INDEX IF NOT EXISTS idx_audit_logs_user_created
    ON audit_logs (user_id, created_at DESC)
    WHERE user_id IS NOT NULL;

-- Scan queue Prometheus metrics & SKIP LOCKED priority/created_at ordering
CREATE INDEX IF NOT EXISTS idx_scan_jobs_status
    ON scan_jobs (status);

CREATE INDEX IF NOT EXISTS idx_scan_jobs_claim_order
    ON scan_jobs (priority DESC, created_at ASC, next_run_at ASC)
    WHERE status IN ('queued', 'failed');

-- Pod-image reverse FK lookup for ON DELETE CASCADE and image-to-pod joins
CREATE INDEX IF NOT EXISTS idx_pod_images_image_id
    ON pod_images (image_id);

-- Active policy exception lookup during AdmissionReview v1 validation
CREATE INDEX IF NOT EXISTS idx_exceptions_active_policy
    ON exceptions (exception_type, start_date, end_date)
    WHERE status = 'active' AND deleted_at IS NULL;

-- Active external SSO provider lookup on login page
CREATE INDEX IF NOT EXISTS idx_external_auth_active
    ON external_auth_config (id)
    WHERE is_active = TRUE AND deleted_at IS NULL;

-- Historical image vulnerability trends across clusters
CREATE INDEX IF NOT EXISTS idx_hist_imgs_saved_date
    ON history_kubernetes_images (saved_date DESC, cluster_id);
