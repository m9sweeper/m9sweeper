---
id: kubesec
order: 12
category: "Security Tools"
title: "Native Rust Kubesec Scoring"
summary: "In-process Pod/Deployment security scoring with zero external sidecar."
---

POST /api/kubesec and POST /api/kubesec/{clusterId} score Kubernetes YAML/JSON manifests in-process via m9_shared::kubesec, checking privileged, hostNetwork, hostPID, docker.sock, CAP_SYS_ADMIN, runAsNonRoot, readOnlyRootFilesystem, seccompProfile, and resource limits.

The Cluster → Kubesec tab includes one-click Hardened vs Privileged sample manifests and full Critical, Recommendations (Advise), and Passed Controls breakdown tables.
