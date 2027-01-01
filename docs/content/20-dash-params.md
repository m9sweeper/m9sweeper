---
id: dash-params
order: 20
category: "Reference"
title: "m9-dash Parameters, CLI & PostgreSQL 19 Indexes"
summary: "Environment variables, m9-dash cli subcommands, and zero-seqscan PostgreSQL 19 schema."
---

CLI Subcommands (m9-dash cli <cmd>):
- bootstrap (wait + migrate + users:init + cluster:seed + registries:init)
- info, database:wait, database:migrate, users:init, cluster:seed, registries:init
- cluster:sync, populate:kubernetes-history, sync:exception-status, retention:prune, demo:seed

Key Environment Variables:
- SERVER_HOST, SERVER_PORT (3000), SERVER_BASE_URL
- TOKIO_WORKER_THREADS (default 2 in Helm; auto-clamped to cgroup CPU quota when unset), DATABASE_POOL_MAX (default 15, 10 on Falco bulkhead)
- TLS_PORT (8443), TLS_CERT_PATH, TLS_KEY_PATH (enables native Rustls HTTPS webhook listener)
- M9_SERVER_MODE (full | falco-only), M9_CRON_ENABLED, ADMISSION_CONTROLLER_DEFAULT_ACTION (deny | allow)
- DATABASE_URL or DATABASE_CONNECTION_{HOST,PORT,DATABASE,USERNAME,PASSWORD}
- M9_ENCRYPTION_KEY, M9SWEEPER_API_KEY, SMTP_{HOST,PORT,USERNAME,PASSWORD,FROM}, SENDGRID_API_KEY

Default Helm Pod Resources (empirically right-sized for PSS-restricted clusters):
- m9-dash: requests 50m / 32Mi → limits 500m / 256Mi (measured idle ~2–10Mi; burst headroom for Argon2id logins & large CycloneDX SBOMs)
- m9-dash-falco (bulkhead): requests 25m / 16Mi → limits 500m / 128Mi (measured idle ~1–6Mi)
- m9-trawler & trivy-k8s CronJob: requests 100m / 256Mi → limits 1000m / 1536Mi with GOMEMLIMIT=1200MiB, GOMAXPROCS=1, and 4Gi emptyDir.sizeLimit (Trivy's uncompressed BoltDB is ~1.9Gi on disk; point trawler.trivyServerUrl at a shared Trivy server to drop per-replica RAM to ~512Mi)
- Bundled PostgreSQL 19: requests 100m / 128Mi → limits 1000m / 512Mi, tuned with shared_buffers=64MB, work_mem=4MB, maintenance_work_mem=32MB, max_connections=50.

Database Migrations:
- 0001_initial_schema.sql (46 tables) + 0002_query_indexes.sql (15 hot-path indexes) + 0003_sbom_and_posture.sql (image_sboms, image_sbom_components, cluster_posture_findings + 4 indexes), validated via live PostgreSQL 19 EXPLAIN tests so all 28 core queries hit indexes.
