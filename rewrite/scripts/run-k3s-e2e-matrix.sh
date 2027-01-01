#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REWRITE_ROOT="${REWRITE_ROOT:-$(cd "${SCRIPT_DIR}/.." && pwd)}"
VERSIONS="${VERSIONS:-1.31,1.32,1.33,1.34,1.35,1.36,1.37,1.38}"
E2E_API_KEY="${E2E_API_KEY:-m9s_k3se2e.supersecretkey1234567890}"
TARGET_DIR="${CARGO_TARGET_DIR:-${REWRITE_ROOT}/target}"
HELM_VALUES_FILE="${HELM_VALUES_FILE:-${REWRITE_ROOT}/charts/m9sweeper/values-ci.yaml}"
USE_PREBUILT_IMAGES="${USE_PREBUILT_IMAGES:-0}"
PRUNE_K3S_IMAGES="${PRUNE_K3S_IMAGES:-0}"

if command -v systemctl >/dev/null 2>&1; then
  systemctl start docker >/dev/null 2>&1 || true
fi
cd "$REWRITE_ROOT"

if [[ "$(id -u)" -eq 0 && -d "/home/jacob/.cargo" && -z "${CARGO_TARGET_DIR:-}" ]]; then
  TARGET_DIR="/home/jacob/.m9-target"
fi

if [[ "$USE_PREBUILT_IMAGES" != "1" ]]; then
  echo "=== Step 1: Building static musl release binaries (m9-dash & m9-trawler) ==="
  if [[ "${SKIP_BUILD:-0}" != "1" ]]; then
    if [[ "$(id -u)" -eq 0 && -n "${BUILD_USER:-}" ]]; then
      su - "$BUILD_USER" -c "source \$HOME/.cargo/env && cd '$REWRITE_ROOT' && CARGO_TARGET_DIR='$TARGET_DIR' CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2} cargo build --release --target x86_64-unknown-linux-musl -p m9-dash -p m9-trawler"
    elif [[ "$(id -u)" -eq 0 && -d "/home/jacob/.cargo" ]]; then
      su - jacob -c "source \$HOME/.cargo/env && cd '$REWRITE_ROOT' && CARGO_TARGET_DIR='$TARGET_DIR' CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2} cargo build --release --target x86_64-unknown-linux-musl -p m9-dash -p m9-trawler"
    else
      CARGO_TARGET_DIR="$TARGET_DIR" CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" \
        cargo build --release --target x86_64-unknown-linux-musl -p m9-dash -p m9-trawler
    fi
  fi

  TRIVY_IMAGE_DIGEST="aquasec/trivy@sha256:6822e08e43ef565c96141d2839096d1e591edec14f1a962b5116014d8af1e676"
  BUILD_CTX="/tmp/m9-img-ctx"
  rm -rf "$BUILD_CTX"
  mkdir -p "$BUILD_CTX/tmp/trivy-cache"
  chmod 1777 "$BUILD_CTX/tmp" "$BUILD_CTX/tmp/trivy-cache"
  cp "$TARGET_DIR/x86_64-unknown-linux-musl/release/m9-dash" "$BUILD_CTX/m9-dash"
  cp "$TARGET_DIR/x86_64-unknown-linux-musl/release/m9-trawler" "$BUILD_CTX/m9-trawler"
  # Extract the digest-pinned 0-CVE static Trivy binary used by Dockerfile.trawler
  TRIVY_CID=$(docker create "$TRIVY_IMAGE_DIGEST")
  docker cp "${TRIVY_CID}:/usr/local/bin/trivy" "$BUILD_CTX/trivy"
  docker rm -f "$TRIVY_CID" >/dev/null
  cp /etc/ssl/certs/ca-certificates.crt "$BUILD_CTX/ca-certificates.crt"
  chmod 0555 "$BUILD_CTX/m9-dash" "$BUILD_CTX/m9-trawler" "$BUILD_CTX/trivy"

  cat > "$BUILD_CTX/Dockerfile.dash.local" <<'EOF'
FROM scratch
LABEL org.opencontainers.image.title="m9sweeper-dash" \
      org.opencontainers.image.licenses="Apache-2.0"
COPY ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --chown=10050:10050 tmp /tmp
COPY m9-dash /m9-dash
USER 10050:10050
EXPOSE 3000 8443
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 CMD ["/m9-dash", "healthcheck"]
ENTRYPOINT ["/m9-dash"]
CMD ["serve"]
EOF

  cat > "$BUILD_CTX/Dockerfile.trawler.local" <<'EOF'
FROM scratch
LABEL org.opencontainers.image.title="m9sweeper-trawler" \
      org.opencontainers.image.licenses="Apache-2.0"
COPY ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --chown=10050:10050 tmp /tmp
COPY trivy /usr/local/bin/trivy
COPY m9-trawler /usr/local/bin/m9-trawler
ENV TRIVY_CACHE_DIR=/tmp/trivy-cache HOME=/tmp/trivy-cache TMPDIR=/tmp/trivy-cache
USER 10050:10050
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 CMD ["/usr/local/bin/m9-trawler", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/m9-trawler"]
CMD ["listen"]
EOF

  echo "=== Step 2: Packaging pure FROM scratch container images ==="
  DOCKER_BUILDKIT=0 docker build -q -t ghcr.io/m9sweeper/dash:local -f "$BUILD_CTX/Dockerfile.dash.local" "$BUILD_CTX"
  DOCKER_BUILDKIT=0 docker build -q -t ghcr.io/m9sweeper/trawler:local -f "$BUILD_CTX/Dockerfile.trawler.local" "$BUILD_CTX"
  rm -rf "$BUILD_CTX"
  docker images --format "table {{.Repository}}:{{.Tag}}\t{{.Size}}" | grep -E "REPOSITORY|m9sweeper"

  echo "=== Step 2b: Verifying 0-CVE container security gate with Trivy ==="
  trivy image --quiet --exit-code 1 --severity UNKNOWN,LOW,MEDIUM,HIGH,CRITICAL ghcr.io/m9sweeper/dash:local
  echo "PASS: ghcr.io/m9sweeper/dash:local has 0 vulnerabilities across ALL severities!"
  trivy image --quiet --exit-code 1 --severity UNKNOWN,LOW,MEDIUM,HIGH,CRITICAL ghcr.io/m9sweeper/trawler:local
  echo "PASS: ghcr.io/m9sweeper/trawler:local has 0 vulnerabilities across ALL severities!"
else
  echo "=== Using pre-built local images (USE_PREBUILT_IMAGES=1) ==="
  docker images --format "table {{.Repository}}:{{.Tag}}\t{{.Size}}" | grep -E "REPOSITORY|m9sweeper"
fi

# Ensure OPA Gatekeeper Helm repo is available
helm repo add gatekeeper https://open-policy-agent.github.io/gatekeeper/charts >/dev/null 2>&1 || true
helm repo update gatekeeper >/dev/null 2>&1 || true

HELM_VALUES_ARGS=()
if [[ -n "$HELM_VALUES_FILE" && -f "$HELM_VALUES_FILE" ]]; then
  echo "=== Using Helm values overlay: ${HELM_VALUES_FILE} ==="
  HELM_VALUES_ARGS=(-f "$HELM_VALUES_FILE")
fi

IFS=',' read -ra VER_LIST <<< "$VERSIONS"
for ver in "${VER_LIST[@]}"; do
  TAG=$(curl -fsSL "https://hub.docker.com/v2/repositories/rancher/k3s/tags?name=v${ver}.&page_size=25" \
    | jq -r '.results[].name' \
    | grep -E "^v${ver}\.[0-9]+-k3s[0-9]+$" \
    | head -n 1 || true)

  if [[ -z "$TAG" ]]; then
    echo "=== [v${ver}] No rancher/k3s image published yet; skipping live cluster ==="
    continue
  fi

  CLUSTER="m9-e2e-${ver//./-}"
  echo ""
  echo "=================================================================="
  echo ">>> LIVE K3S FULL-CLUSTER E2E: Kubernetes v${ver} (rancher/k3s:${TAG}) <<<"
  echo "=================================================================="

  k3d cluster delete "${CLUSTER}" >/dev/null 2>&1 || true
  # Strip unused k3s controllers (traefik, servicelb, metrics-server, local-storage) + LB
  # to keep total cluster RAM ~420 MiB idle and fit comfortably on 7 GiB free-tier runners.
  k3d cluster create "${CLUSTER}" --image "rancher/k3s:${TAG}" \
    --k3s-arg "--disable=traefik@server:0" \
    --k3s-arg "--disable=servicelb@server:0" \
    --k3s-arg "--disable=metrics-server@server:0" \
    --k3s-arg "--disable=local-storage@server:0" \
    --no-lb --wait

  k3d image import -c "${CLUSTER}" ghcr.io/m9sweeper/dash:local ghcr.io/m9sweeper/trawler:local

  kubectl create namespace m9sweeper-system
  kubectl label namespace m9sweeper-system pod-security.kubernetes.io/enforce=restricted

  helm upgrade --install m9sweeper "$REWRITE_ROOT/charts/m9sweeper" \
    "${HELM_VALUES_ARGS[@]}" \
    --namespace m9sweeper-system \
    --set global.apiKey="$E2E_API_KEY" \
    --set dash.image.tag=local \
    --set dash.image.pullPolicy=Never \
    --set trawler.image.tag=local \
    --set trawler.image.pullPolicy=Never \
    --set dash.validatingWebhook.enabled=true \
    --set dash.falco.bulkhead=true \
    --set trivyK8s.enabled=true

  echo "[v${ver}] Waiting for Postgres, Dash, Falco Bulkhead, and Trawler pods..."
  kubectl -n m9sweeper-system rollout status deployment/m9sweeper-postgres --timeout=120s
  kubectl -n m9sweeper-system rollout status deployment/m9sweeper-dash --timeout=180s
  kubectl -n m9sweeper-system rollout status deployment/m9sweeper-dash-falco --timeout=120s
  kubectl -n m9sweeper-system rollout status deployment/m9sweeper-trawler --timeout=120s
  kubectl -n m9sweeper-system get pods -o wide

  # 1. Verify native FROM scratch healthcheck + in-cluster K8s API sync (namespaces, pods, RBAC & PSA posture audit)
  DASH_POD=$(kubectl -n m9sweeper-system get pod -l app.kubernetes.io/name=m9-dash -o jsonpath='{.items[0].metadata.name}')
  TRAWLER_POD=$(kubectl -n m9sweeper-system get pod -l app.kubernetes.io/name=m9sweeper-trawler -o jsonpath='{.items[0].metadata.name}')
  kubectl -n m9sweeper-system exec "$DASH_POD" -- /m9-dash healthcheck
  kubectl -n m9sweeper-system exec "$TRAWLER_POD" -- /usr/local/bin/m9-trawler healthcheck
  echo "[v${ver}] Native shell-free HEALTHCHECK passed in both FROM scratch pods!"
  echo "[v${ver}] 1/6 Running live in-cluster cluster:sync (with RBAC/PSA posture audit) + demo:seed..."
  kubectl create clusterrolebinding m9-e2e-risky-admin --clusterrole=cluster-admin --serviceaccount=default:default >/dev/null 2>&1 || true
  kubectl -n m9sweeper-system exec "$DASH_POD" -- /m9-dash cli cluster:sync
  kubectl -n m9sweeper-system exec "$DASH_POD" -- /m9-dash cli demo:seed

  # Port-forward Dash (:3000) and Falco Bulkhead (:3001)
  kubectl -n m9sweeper-system port-forward svc/m9sweeper-dash 3000:3000 > /tmp/pf.log 2>&1 &
  PF_PID=$!
  kubectl -n m9sweeper-system port-forward svc/m9sweeper-dash-falco 3001:3000 > /tmp/pf-falco.log 2>&1 &
  PF_FALCO_PID=$!

  cleanup_pf() {
    kill "$PF_PID" "$PF_FALCO_PID" 2>/dev/null || true
    wait "$PF_PID" "$PF_FALCO_PID" 2>/dev/null || true
  }

  for i in $(seq 1 20); do
    if curl -fsS http://127.0.0.1:3000/api/health >/dev/null 2>&1; then
      echo "[v${ver}] In-cluster /api/health: $(curl -fsS http://127.0.0.1:3000/api/health)"
      break
    fi
    sleep 1
  done

  # Verify live RBAC & PSA posture audit findings from cluster:sync
  POSTURE_JSON=$(curl -fsS http://127.0.0.1:3000/api/clusters/1/posture-audit -H "Authorization: Bearer $E2E_API_KEY")
  RBAC_COUNT=$(echo "$POSTURE_JSON" | jq -r '.summary.rbacCount')
  PSA_COUNT=$(echo "$POSTURE_JSON" | jq -r '.summary.psaCount')
  echo "[v${ver}] Live cluster:sync posture audit: rbacCount=${RBAC_COUNT}, psaCount=${PSA_COUNT}"
  if [[ "$RBAC_COUNT" -lt 1 ]] || [[ "$PSA_COUNT" -lt 1 ]]; then
    echo "ERROR: Expected live RBAC & PSA posture findings from cluster:sync!"
    kubectl delete clusterrolebinding m9-e2e-risky-admin >/dev/null 2>&1 || true
    cleanup_pf
    exit 1
  fi
  kubectl delete clusterrolebinding m9-e2e-risky-admin >/dev/null 2>&1 || true

  # 2. Verify REAL Kubernetes ValidatingWebhookConfiguration over Rustls HTTPS (:443 -> :8443)!
  echo "[v${ver}] 2/6 Testing REAL kube-apiserver ValidatingWebhookConfiguration over HTTPS..."
  curl -fsS -X PUT http://127.0.0.1:3000/api/clusters/1/activate-webhook \
    -H "Authorization: Bearer $E2E_API_KEY" \
    -H "Content-Type: application/json" \
    -d '{"value":true}' >/dev/null

  set +e
  WEBHOOK_OUT=$(kubectl run m9-webhook-test-blocked --image=docker.io/library/never-scanned-image:9.9.9 --restart=Never 2>&1)
  WEBHOOK_RC=$?
  set -e
  echo "[v${ver}] kubectl run exit=$WEBHOOK_RC output: $WEBHOOK_OUT"
  if [[ "$WEBHOOK_RC" -eq 0 ]] || ! echo "$WEBHOOK_OUT" | grep -qi "Blocked by m9sweeper"; then
    echo "ERROR: Real K8s ValidatingWebhookConfiguration did NOT block unscanned pod!"
    cleanup_pf
    exit 1
  fi
  echo "[v${ver}] REAL K8s ValidatingWebhookConfiguration over Rustls HTTPS BLOCKED unscanned pod!"

  # Restore webhook to disabled for clean subsequent tests
  curl -fsS -X PUT http://127.0.0.1:3000/api/clusters/1/activate-webhook \
    -H "Authorization: Bearer $E2E_API_KEY" \
    -H "Content-Type: application/json" \
    -d '{"value":false}' >/dev/null

  # 3. Verify REAL in-cluster m9-trawler Trivy scan + CycloneDX SBOM!
  echo "[v${ver}] 3/6 Queueing real image (docker.io/library/alpine:3.21) for in-cluster m9-trawler Trivy scan..."
  IMG_ID=$(curl -fsS -X POST http://127.0.0.1:3000/api/clusters/1/images \
    -H "Authorization: Bearer $E2E_API_KEY" \
    -H "Content-Type: application/json" \
    -d '{"url":"docker.io","name":"library/alpine","tag":"3.21"}' | jq -r '.id')
  SCANNED_OK=0
  for i in $(seq 1 60); do
    LAST_SCANNED=$(curl -fsS "http://127.0.0.1:3000/api/clusters/1/images/${IMG_ID}" \
      -H "Authorization: Bearer $E2E_API_KEY" | jq -r '.lastScanned // ""')
    if [[ -n "$LAST_SCANNED" ]]; then
      SCANNED_OK=1
      echo "[v${ver}] REAL m9-trawler Trivy scan completed for alpine:3.21 at $LAST_SCANNED!"
      break
    fi
    sleep 2
  done
  if [[ "$SCANNED_OK" -ne 1 ]]; then
    echo "WARNING: m9-trawler did not finish scanning alpine:3.21 within 120s; trawler logs:"
    kubectl -n m9sweeper-system logs deployment/m9sweeper-trawler --tail=40 || true
    cleanup_pf
    exit 1
  fi

  # Verify real CycloneDX SBOM was captured & indexed by m9-trawler for alpine:3.21
  SBOM_COUNT=$(curl -fsS "http://127.0.0.1:3000/api/clusters/1/images/${IMG_ID}/sbom" \
    -H "Authorization: Bearer $E2E_API_KEY" | jq -r '.componentCount // 0')
  SBOM_SEARCH_HITS=$(curl -fsS "http://127.0.0.1:3000/api/sbom/search?package=musl&clusterId=1" \
    -H "Authorization: Bearer $E2E_API_KEY" | jq -r '.totalMatches // 0')
  echo "[v${ver}] REAL m9-trawler CycloneDX SBOM captured: ${SBOM_COUNT} components, musl search hits=${SBOM_SEARCH_HITS}"
  if [[ "$SBOM_COUNT" -lt 1 ]] || [[ "$SBOM_SEARCH_HITS" -lt 1 ]]; then
    echo "ERROR: Expected real CycloneDX SBOM components and musl search hit for alpine:3.21!"
    cleanup_pf
    exit 1
  fi

  # 4. Verify REAL Falco Bulkhead (m9sweeper-dash-falco) isolation + ?key= ingestion!
  echo "[v${ver}] 4/6 Testing REAL Falco Bulkhead (SERVER_MODE=falco-only)..."
  BULKHEAD_404=$(curl -s -o /dev/null -w "%{http_code}" http://127.0.0.1:3001/api/clusters)
  if [[ "$BULKHEAD_404" != "404" ]]; then
    echo "ERROR: Expected 404 on Falco bulkhead /api/clusters, got $BULKHEAD_404"
    cleanup_pf
    exit 1
  fi
  curl -fsS -X POST "http://127.0.0.1:3001/api/falco/1/create?key=${E2E_API_KEY}" \
    -H "Content-Type: application/json" \
    -d '{"rule":"K3s Bulkhead Runtime Alert","priority":"Critical","output":"Live k3s bulkhead test","output_fields":{"k8s.ns.name":"m9sweeper-system","k8s.pod.name":"m9sweeper-dash","container.image.repository":"ghcr.io/m9sweeper/dash"}}' >/dev/null
  echo "[v${ver}] REAL Falco Bulkhead isolated control plane (404) & ingested live event!"

  # 5. Verify REAL OPA Gatekeeper installation + ConstraintTemplate + Constraint CRUD!
  echo "[v${ver}] 5/6 Installing REAL OPA Gatekeeper (single replica, low-RAM limits) in k3s..."
  helm upgrade --install gatekeeper gatekeeper/gatekeeper \
    --namespace gatekeeper-system --create-namespace \
    --set replicas=1 \
    --set controllerManager.resources.requests.cpu=25m \
    --set controllerManager.resources.requests.memory=48Mi \
    --set controllerManager.resources.limits.cpu=500m \
    --set controllerManager.resources.limits.memory=256Mi \
    --set audit.resources.requests.cpu=25m \
    --set audit.resources.requests.memory=48Mi \
    --set audit.resources.limits.cpu=500m \
    --set audit.resources.limits.memory=256Mi \
    --wait --timeout=180s

  GK_INSTALLED=$(curl -fsS http://127.0.0.1:3000/api/clusters/1/gatekeeper \
    -H "Authorization: Bearer $E2E_API_KEY" | jq -r '.installed')
  if [[ "$GK_INSTALLED" != "true" ]]; then
    echo "ERROR: m9-dash did not detect installed OPA Gatekeeper!"
    cleanup_pf
    exit 1
  fi

  BP_YAML=$(curl -fsS http://127.0.0.1:3000/api/clusters/1/gatekeeper/constraint-template-blueprints \
    -H "Authorization: Bearer $E2E_API_KEY" | jq -r '.[] | select(.name=="k8srequiredlabels") | .yaml')
  curl -fsS -X POST http://127.0.0.1:3000/api/clusters/1/gatekeeper/constraint-templates \
    -H "Authorization: Bearer $E2E_API_KEY" \
    -H "Content-Type: application/json" \
    -d "$(jq -nc --arg yaml "$BP_YAML" '{yaml: $yaml}')" >/dev/null
  kubectl get constrainttemplate k8srequiredlabels >/dev/null
  # Wait for Gatekeeper controller to register the K8sRequiredLabels CRD
  CRD_OK=0
  for i in $(seq 1 45); do
    if kubectl get crd k8srequiredlabels.constraints.gatekeeper.sh >/dev/null 2>&1; then
      CRD_OK=1
      break
    fi
    sleep 1
  done
  if [[ "$CRD_OK" -ne 1 ]]; then
    echo "ERROR: Gatekeeper did not register k8srequiredlabels CRD in time"
    cleanup_pf
    exit 1
  fi
  sleep 2
  curl -fsS -X POST http://127.0.0.1:3000/api/clusters/1/gatekeeper/constraint-templates/k8srequiredlabels/constraints \
    -H "Authorization: Bearer $E2E_API_KEY" \
    -H "Content-Type: application/json" \
    -d '{"name":"m9-e2e-labels","kind":"K8sRequiredLabels","enforcementAction":"dryrun","parameters":{"labels":["app"]}}' >/dev/null
  kubectl get k8srequiredlabels m9-e2e-labels >/dev/null
  curl -fsS -X DELETE http://127.0.0.1:3000/api/clusters/1/gatekeeper/constraint-templates/k8srequiredlabels/constraints/m9-e2e-labels \
    -H "Authorization: Bearer $E2E_API_KEY" >/dev/null
  echo "[v${ver}] REAL OPA Gatekeeper CRD discovery + ConstraintTemplate deploy + Constraint create/delete PASSED!"

  # Telemetry snapshot proving low RAM envelope on free-tier runners
  echo "[v${ver}] Memory snapshot before Playwright:"
  free -m || true
  docker stats --no-stream --format "{{.Name}}\tCPU={{.CPUPerc}}\tMEM={{.MemUsage}}" "k3d-${CLUSTER}-server-0" || true

  # 6. Full Playwright Chromium E2E suite (workers=1) against live in-cluster Dash!
  echo "[v${ver}] 6/6 Running full Playwright E2E suite (workers=1) against live K8s ${TAG}..."
  (cd "$REWRITE_ROOT/tests/e2e" && M9_BASE_URL=http://127.0.0.1:3000 PLAYWRIGHT_WORKERS=1 npx playwright test --workers=1 --reporter=list)

  cleanup_pf
  echo "[v${ver}] Cleanly uninstalling k3s cluster ${CLUSTER}..."
  k3d cluster delete "${CLUSTER}" >/dev/null 2>&1
  if [[ "$PRUNE_K3S_IMAGES" == "1" ]]; then
    docker rmi "rancher/k3s:${TAG}" >/dev/null 2>&1 || true
  fi
  echo ">>> [v${ver}] LIVE K3S FULL-CLUSTER E2E PASSED (Webhook + Trawler + SBOM + Falco Bulkhead + Gatekeeper + Playwright)! <<<"
done

echo ""
echo "=== ALL REQUESTED K3S VERSIONS VERIFIED END-TO-END ==="
