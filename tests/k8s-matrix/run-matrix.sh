#!/usr/bin/env bash
set -euo pipefail

# Multi-Version Kubernetes Automated Test Matrix (Last 8 versions: K8s 1.31 through 1.38)
# Runs Unit/Schema (helm lint + kubeconform) and optional live k3d full-cluster E2E.
# Sized to run comfortably on standard GitHub free-tier runners (2 vCPU / 7 GiB RAM).

VERSIONS="${VERSIONS:-1.31,1.32,1.33,1.34,1.35,1.36,1.37,1.38}"
TIERS="${TIERS:-unit,e2e}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REWRITE_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"

echo "=== m9sweeper v2 K8s Matrix Runner (versions=${VERSIONS}, tiers=${TIERS}) ==="

if [[ "$TIERS" == *"unit"* ]]; then
  echo ">>> Running Helm strict lint (default & values-ci.yaml)..."
  helm lint "${REWRITE_ROOT}/charts/m9sweeper" --strict
  helm lint "${REWRITE_ROOT}/charts/m9sweeper" --strict -f "${REWRITE_ROOT}/charts/m9sweeper/values-ci.yaml"
fi

IFS=',' read -ra VER_LIST <<< "$VERSIONS"
for ver in "${VER_LIST[@]}"; do
  echo ""
  echo ">>> Kubernetes v${ver} <<<"

  if [[ "$TIERS" == *"unit"* ]]; then
    echo "[v${ver}] Running Helm template + kubeconform strict schema validation..."
    RENDERED=$(helm template m9sweeper "${REWRITE_ROOT}/charts/m9sweeper" \
      --kube-version "${ver}.0" \
      --set dash.validatingWebhook.enabled=true \
      --set dash.falco.bulkhead=true \
      --set dash.ingress.enabled=true \
      --set "dash.ingress.hosts[0].host=m9.local" \
      --set "dash.ingress.hosts[0].paths[0].path=/" \
      --set trivyK8s.enabled=true)

    # Assert zero removed/deprecated K8s API versions
    if echo "$RENDERED" | grep -qE "apiVersion: (policy/v1beta1|batch/v1beta1|extensions/v1beta1|networking\.k8s\.io/v1beta1|admissionregistration\.k8s\.io/v1beta1)"; then
      echo "ERROR: Deprecated Kubernetes API version detected in rendered manifests!" >&2
      exit 1
    fi

    echo "$RENDERED" | kubeconform -strict -ignore-missing-schemas -summary
  fi
done

if [[ "$TIERS" == *"integration"* || "$TIERS" == *"e2e"* ]]; then
  VERSIONS="$VERSIONS" bash "${REWRITE_ROOT}/scripts/run-k3s-e2e-matrix.sh"
fi

echo "=== Matrix run complete! ==="
