---
id: gatekeeper-exceptions
order: 11
category: "OPA Gatekeeper"
title: "Gatekeeper Exceptions & Pod Compliance"
summary: "Safe JSON-escaped Rego exception patching and per-pod violation drill-down."
---

Gatekeeper exceptions are serialized via serde_json::to_string before injection into Rego v1 blocks, preventing Rego injection attacks. Only ADMIN and SUPER_ADMIN roles can create or delete Gatekeeper templates and constraints.
