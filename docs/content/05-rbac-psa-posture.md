---
id: rbac-psa-posture
order: 5
category: "Security Tools"
title: "Kubernetes RBAC & Pod Security Admission (PSA) Posture Audit"
summary: "Automatic detection of cluster-admin / wildcard * ClusterRoleBindings and namespaces missing pod-security.kubernetes.io/enforce=restricted."
---

During every "m9-dash cli cluster:sync" cycle (and the scheduled background sync), m9-dash audits the cluster's live Kubernetes RBAC and Pod Security Admission configuration:

- Pod Security Admission (PSA): Inspects all non-system namespaces and flags any namespace missing "pod-security.kubernetes.io/enforce=restricted" (HIGH if unlabeled or privileged, MEDIUM if baseline) with an exact "kubectl label namespace ..." remediation command.
- RBAC Least-Privilege Audit: Scans ClusterRoles for wildcard "*" verbs on "*" resources (HIGH) and ClusterRoleBindings granting "cluster-admin" (CRITICAL) or binding wildcard ClusterRoles (HIGH) to non-system subjects, surfacing the bound subjects directly in the finding.

Findings are persisted in cluster_posture_findings (indexed by cluster_id, category, severity), served via GET /api/clusters/{clusterId}/posture-audit, displayed in the Cluster → Summary tab, and accessible to the AI Security Copilot via the get_posture_audit read tool.
