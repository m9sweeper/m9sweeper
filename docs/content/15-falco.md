---
id: falco
order: 15
category: "Security Tools"
title: "Project Falco Runtime Security & Bulkhead"
summary: "Falcosidekick webhook ingestion, SHA-256 anomaly signatures, scoped ignore/silence rules, throttled SMTP alerts, and bulkhead isolation."
---

Webhook Ingestion:
- Point Falcosidekick's webhook.address to:
  POST https://<m9-dash-or-bulkhead>/api/falco/{clusterId}/create?key=<FALCO_API_KEY>
- Events receive deterministic SHA-256 anomaly_signature and anomaly_signature_global hashes.

Scoped Rules & Throttled Email Alerts:
- Configure org-wide ignore (drop event), silence (store event, skip email), or email rules in Organization → Falco Rules, matched by rule name, optional image pattern, and cluster scope (falco_rules_cluster).
- Configure per-cluster notification settings in Cluster → Falco: enable toggle, throttle window (anomalyFrequencyDays), recipients (allAdmin or custom emailList), and 6 severity toggles (Emergency, Alert, Critical, Error, Warning, Notice). Alert deduplication is tracked in falco_email.
- Click "Inspect" on any event to view raw JSON plus Related Occurrences sharing the same anomaly signature, or export events as formula-safe CSV (/api/falco/download).
