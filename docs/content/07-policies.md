---
id: policies
order: 7
category: "Image Scanning"
title: "Policies & Standalone Scanners CRUD"
summary: "Configure 10-threshold fixable/unfixable severity limits, grace periods, Automatic Temporary Exceptions, and Scanners."
---

Policies evaluate Trivy findings with strict count <= limit boundary semantics across 10 severity buckets (fixable/unfixable Critical, Major, Medium, Low, Negligible).

Enabling tempExceptionEnabled automatically creates time-bounded temporary exceptions for newly discovered CVEs on running workloads and alerts admins.

Manage scanners either inline on a policy or via the standalone Scanners REST API:
- GET/POST /api/scanners
- GET /api/scanners/policy/{policyId}
- PUT/DELETE /api/scanners/{id}
