---
id: advanced-install
order: 3
category: "Getting Started"
title: "Advanced Install (TLS, Ingress, Gateway API, Istio, Bulkhead)"
summary: "Production Helm configuration: native Rustls HTTPS webhook TLS, cert-manager, Gateway API HTTPRoute, Falco bulkhead, SMTP/SendGrid."
---

Admission Webhook TLS:
- Zero-config mode (default): Helm generates a CA + leaf cert via genSignedCert/lookup in Secret "<release>-webhook-tls", mounts it at /etc/m9-tls, and starts m9-dash's native tokio-rustls HTTPS listener on port 8443 (Service port 443).
- cert-manager mode: Set dash.validatingWebhook.certManager.enabled=true to inject caBundle via cert-manager.io/inject-ca-from.

Ingress & Service Mesh:
- Enable dash.ingress.enabled=true for Ingress v1 or dash.gatewayApi.enabled=true for Gateway API v1 HTTPRoute.
- Enable dash.istio.enabled=true for Istio PeerAuthentication / mTLS support.

Falco Bulkhead Isolation:
- Enable dash.falco.bulkhead=true to deploy a dedicated "<release>-dash-falco" Deployment + Service running M9_SERVER_MODE=falco-only. Only /api/falco/* and /api/health are exposed; control-plane endpoints return 404.
