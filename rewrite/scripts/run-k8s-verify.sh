#!/usr/bin/env bash
set -euo pipefail

systemctl start docker || true
cd /mnt/c/Users/jacob/projects/m9sweeper/rewrite

echo "=== 1. Helm lint + kubeconform across K8s 1.34..1.38 ==="
helm lint --strict charts/m9sweeper

for ver in 1.34 1.35 1.36 1.37 1.38; do
  echo ""
  echo ">>> Kubernetes v${ver} <<<"
  helm template m9sweeper charts/m9sweeper \
    --kube-version "${ver}.0" \
    --set dash.validatingWebhook.enabled=true \
    --set trivyK8s.enabled=true \
    --set dash.ingress.enabled=true \
    --set "dash.ingress.hosts[0].host=m9.local" \
    --set "dash.ingress.hosts[0].paths[0].path=/" | \
    kubeconform -strict -ignore-missing-schemas -summary

  TAG=$(curl -fsSL "https://hub.docker.com/v2/repositories/rancher/k3s/tags?name=v${ver}.&page_size=25" \
    | jq -r '.results[].name' \
    | grep -E "^v${ver}\.[0-9]+-k3s[0-9]+$" \
    | head -n 1 || true)

  if [[ -z "$TAG" ]]; then
    echo "[v${ver}] No rancher/k3s image published yet on Docker Hub; schema-validated only."
    continue
  fi

  CLUSTER="m9-k8s-${ver//./-}"
  echo "[v${ver}] Booting live k3d cluster (${CLUSTER}) with rancher/k3s:${TAG}..."
  k3d cluster delete "${CLUSTER}" >/dev/null 2>&1 || true
  k3d cluster create "${CLUSTER}" --image "rancher/k3s:${TAG}" --no-lb --wait

  kubectl create namespace m9sweeper-system
  kubectl label namespace m9sweeper-system pod-security.kubernetes.io/enforce=restricted

  helm upgrade --install m9sweeper charts/m9sweeper \
    --namespace m9sweeper-system \
    --set dash.validatingWebhook.enabled=true \
    --set trivyK8s.enabled=true

  kubectl -n m9sweeper-system get deployments,services,secrets,cronjobs
  kubectl get validatingwebhookconfiguration | grep m9sweeper
  kubectl get clusterrole m9sweeper-dash-reader

  k3d cluster delete "${CLUSTER}" >/dev/null 2>&1
  echo "[v${ver}] LIVE K8S INSTALL PASSED (${TAG})"
done

echo ""
echo "=== FULL 5-VERSION KUBERNETES MATRIX COMPLETE ==="
