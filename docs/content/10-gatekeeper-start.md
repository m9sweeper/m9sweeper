---
id: gatekeeper-start
order: 10
category: "OPA Gatekeeper"
title: "Gatekeeper v3 (Rego v1 targets[].code)"
summary: "Native templates.gatekeeper.sh/v1 discovery, embedded Rego v1 blueprints, and live ConstraintTemplate/Constraint CRUD."
---

m9sweeper v2 automatically discovers templates.gatekeeper.sh/v1 (falling back to v1beta1) via GET /api/clusters/{clusterId}/gatekeeper and displays live installation status and active deployed templates.

All 5 embedded blueprints (k8srequiredlabels, k8sallowedrepos, k8sdisallowedtags, k8scontainerlimits, k8spspprivilegedcontainer) use Gatekeeper v3's official targets[].code format (engine: Rego, source.version: "v1") and compile cleanly on modern OPA Gatekeeper.

From Cluster → Gatekeeper:
- Click "Deploy Template to Cluster" on any blueprint (POST /api/clusters/{id}/gatekeeper/constraint-templates) or delete deployed templates (DELETE .../constraint-templates/{name}).
- Create constraints with custom name, enforcementAction (dryrun, warn, or deny), and dynamic JSON Schema parameters (POST .../constraints), or list/delete existing constraints (GET/DELETE .../constraints/{name}).
