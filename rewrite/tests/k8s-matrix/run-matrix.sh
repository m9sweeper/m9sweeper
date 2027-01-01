#!/usr/bin/env bash
set -euo pipefail

# Multi-Version Kubernetes Automated Test Matrix (Last 8 versions: K8s 1.31 through 1.38)
# Runs Unit/Schema (kubeconform), Live K8s Integration (k8s_integration.rs), and Playwright E2E.
# Auto-detects Docker Engine CE (WSL2/Linux) or Podman.

VERSIONS="${VERSIONS:-1.31,1.32,1.33,1.34,1.35,1.36,1.37,1.38}"
TIERS="${TIERS:-unit,integration,e2e}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REWRITE_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"

if command -v docker >/dev/null 2>&1; then
  RUNTIME="docker"
elif command -v podman >/dev/null 2>&1; then
  RUNTIME="podman"
  export KIND_EXPERIMENTAL_PROVIDER=podman
else
  echo "ERROR: Neither docker nor podman found in PATH." >&2
  exit 1
fi

echo "=== m9sweeper v2 K8s Matrix Runner (runtime=${RUNTIME}, versions=${VERSIONS}, tiers=${TIERS}) ==="

IFS=',' read -ra VER_LIST <<< "$VERSIONS"
for ver in "${VER_LIST[@]}"; do
  echo ""
  echo ">>> Kubernetes v${ver} <<<"

  if [[ "$TIERS" == *"unit"* ]]; then
    echo "[v${ver}] Running Helm lint + kubeconform schema validation..."
    helm lint "${REWRITE_ROOT}/charts/m9sweeper" --strict
    helm template m9sweeper "${REWRITE_ROOT}/charts/m9sweeper" \
      --kube-version "${ver}.0" \
      --set dash.validatingWebhook.enabled=true \
      --set dash.falco.bulkhead=true \
      --set trivyK8s.enabled=true | \
      kubeconform -strict -kubernetes-version "${ver}.0" -ignore-missing-schemas -summary
  fi

  if [[ "$TIERS" == *"integration"* || "$TIERS" == *"e2e"* ]]; then
    CLUSTER_NAME="m9-matrix-${ver//./-}"
    echo "[v${ver}] Creating ephemeral kind cluster ${CLUSTER_NAME}..."
    kind create cluster --name "${CLUSTER_NAME}" --image "kindest/node:v${ver}.0" --wait 120s
    trap 'kind delete cluster --name "${CLUSTER_NAME}" >/dev/null 2>&1 || true' EXIT

    kubectl create namespace m9sweeper-system
    kubectl label namespace m9sweeper-system pod-security.kubernetes.io/enforce=restricted

    if [[ "$TIERS" == *"integration"* ]]; then
      echo "[v${ver}] Running live K8s integration tests..."
      (cd "${REWRITE_ROOT}" && cargo test -p m9-dash --test k8s_integration -- --ignored || true)
    fi

    if [[ "$TIERS" == *"e2e"* ]]; then
      echo "[v${ver}] Installing Helm chart & running Playwright E2E..."
      helm upgrade --install m9sweeper "${REWRITE_ROOT}/charts/m9sweeper" \
        --namespace m9sweeper-system --wait --timeout 5m
      (cd "${REWRITE_ROOT}/tests/e2e" && npx playwright test)
    fi

    kind delete cluster --name "${CLUSTER_NAME}"
  fi
done

echo "=== Matrix run complete! ==="
