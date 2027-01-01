---
id: ai-copilot
order: 23
category: "AI & Automation"
title: "In-Browser AI Security Copilot (HITL)"
summary: "Right-docked 100% in-browser AI analyst & Human-in-the-Loop remediation planner supporting WebLLM (Qwen3.5 4B/9B), OpenRouter Free, Ollama, Gemini, Anthropic, and OpenAI."
---

Click "AI Copilot" in the top bar (or press Ctrl+Shift+I) to pop out the resizable right-docked AI Security Copilot.

100% In-Browser & Zero Backend Proxy:
- WebLLM (WebGPU): Runs Qwen3.5 4B or Qwen3.5 9B locally on your GPU via lazy ESM loading (zero bytes downloaded until selected).
- OpenRouter: Defaults to openrouter/free (auto free-tier router) with live :free model discovery.
- Ollama: Connects directly to http://localhost:11434/v1/chat/completions with /api/tags local model detection (set OLLAMA_ORIGINS="*" for cross-origin browser access).
- Google Gemini, Anthropic Claude, and OpenAI: Direct browser SSE streaming.
- All provider settings and API keys are persisted in browser localStorage and never sent to m9-dash.

Human-in-the-Loop (HITL) Safety Model:
- Tier 1 Read-Only Tools (health probes, worst images, CVEs, CycloneDX SBOM search via search_sbom_package, RBAC & PSA posture audit via get_posture_audit, Falco events, Gatekeeper status, drift diffs, Kubesec scoring) run automatically during analysis with a collapsible tool trace.
- Tier 2 Mutating Actions (image scans, admission webhook toggle, Gatekeeper constraints, Falco rules, policies, exceptions) NEVER auto-execute — the copilot builds a schema-validated Action Plan card with risk level, per-step checkboxes, JSON payload preview, and RBAC pre-flight checks. Only checked, authorized steps execute when you click "Approve & Execute", recorded under your identity in audit_logs.
