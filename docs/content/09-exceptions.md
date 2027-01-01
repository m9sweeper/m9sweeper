---
id: exceptions
order: 9
category: "Image Scanning"
title: "Policy, Override & Gatekeeper Exceptions"
summary: "5-tier precedence including Override severity downgrade (altSeverity), comments, and READ_ONLY request review."
---

Exceptions support policy, override (re-classifies CVE severity via altSeverity before threshold bucketing), and gatekeeper types.

Workflow & RBAC:
- READ_ONLY users can submit exception requests which are strictly forced to status=review server-side.
- ADMIN / SUPER_ADMIN users can approve/update/deactivate exceptions from Organization → Exceptions.
- All roles can collaborate via per-exception audit Comments (/api/comments/exception/{exceptionId}).
- Expired active exceptions are automatically transitioned to inactive by "m9-dash cli sync:exception-status".
