---
id: easy-install
order: 2
category: "Getting Started"
title: "Easy Install (Helm 3)"
summary: "Install m9sweeper v2 on Kubernetes 1.31–1.38 in one Helm command."
---

Create a PSS-restricted namespace and install with bundled PostgreSQL 19, native HTTPS Validating Webhook, Falco Bulkhead, and scheduled `trivy-k8s` pentesting:

```bash
kubectl create namespace m9sweeper-system
kubectl label namespace m9sweeper-system pod-security.kubernetes.io/enforce=restricted

helm repo add m9sweeper https://m9sweeper.github.io/m9sweeper
helm repo update

helm upgrade --install m9sweeper m9sweeper/m9sweeper -n m9sweeper-system \
  --set global.encryptionKey="$(openssl rand -hex 32)" \
  --set global.apiKey="m9s_trawler.$(openssl rand -hex 16)" \
  --set dash.validatingWebhook.enabled=true \
  --set dash.falco.bulkhead=true \
  --set trivyK8s.enabled=true
```

Or install directly from a local checkout using `./charts/m9sweeper`.

> [!NOTE]
> The `bootstrap` initContainer automatically runs `m9-dash cli bootstrap` to apply all 49 tables plus `0002_query_indexes.sql` and `0003_sbom_and_posture.sql`, and seeds the default SuperAdmin, default cluster, registries, and Trawler API key.
