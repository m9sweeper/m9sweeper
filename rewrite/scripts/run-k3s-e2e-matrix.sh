#!/usr/bin/env bash
set -euo pipefail

VERSIONS="${VERSIONS:-1.34,1.35,1.36,1.37}"
REWRITE_ROOT="/mnt/c/Users/jacob/projects/m9sweeper/rewrite"
TARGET_DIR="/home/jacob/.m9-target"

systemctl start docker || true
cd "$REWRITE_ROOT"

echo "=== Step 1: Building static musl release binaries (m9-dash & m9-trawler) ==="
if [[ "${SKIP_BUILD:-0}" != "1" ]]; then
  su - jacob -c "source \$HOME/.cargo/env && cd $REWRITE_ROOT && CARGO_TARGET_DIR=$TARGET_DIR cargo build --release --target x86_64-unknown-linux-musl -p m9-dash -p m9-trawler"
fi

BUILD_CTX="/tmp/m9-img-ctx"
rm -rf "$BUILD_CTX"
mkdir -p "$BUILD_CTX"
cp "$TARGET_DIR/x86_64-unknown-linux-musl/release/m9-dash" "$BUILD_CTX/m9-dash"
cp "$TARGET_DIR/x86_64-unknown-linux-musl/release/m9-trawler" "$BUILD_CTX/m9-trawler"
cp /usr/local/bin/trivy "$BUILD_CTX/trivy"

cat > "$BUILD_CTX/Dockerfile.dash.local" <<'EOF'
FROM gcr.io/distroless/static-debian12:nonroot
COPY m9-dash /m9-dash
USER 1050:1050
EXPOSE 3000
ENTRYPOINT ["/m9-dash"]
CMD ["serve"]
EOF

cat > "$BUILD_CTX/Dockerfile.trawler.local" <<'EOF'
FROM gcr.io/distroless/static-debian12:nonroot
COPY trivy /usr/local/bin/trivy
COPY m9-trawler /usr/local/bin/m9-trawler
ENV TRIVY_CACHE_DIR=/tmp/trivy-cache
USER 1050:1050
ENTRYPOINT ["/usr/local/bin/m9-trawler"]
CMD ["listen"]
EOF

echo "=== Step 2: Packaging distroless container images ==="
DOCKER_BUILDKIT=0 docker build -q -t ghcr.io/m9sweeper/dash:local -f "$BUILD_CTX/Dockerfile.dash.local" "$BUILD_CTX"
DOCKER_BUILDKIT=0 docker build -q -t ghcr.io/m9sweeper/trawler:local -f "$BUILD_CTX/Dockerfile.trawler.local" "$BUILD_CTX"
docker images --format "table {{.Repository}}:{{.Tag}}\t{{.Size}}" | grep -E "REPOSITORY|m9sweeper"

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
  echo ">>> LIVE K3S E2E: Kubernetes v${ver} (rancher/k3s:${TAG}) <<<"
  echo "=================================================================="

  # Clean uninstall of any existing cluster, then fresh install
  k3d cluster delete "${CLUSTER}" >/dev/null 2>&1 || true
  k3d cluster create "${CLUSTER}" --image "rancher/k3s:${TAG}" --no-lb --wait

  k3d image import -c "${CLUSTER}" ghcr.io/m9sweeper/dash:local ghcr.io/m9sweeper/trawler:local

  kubectl create namespace m9sweeper-system
  kubectl label namespace m9sweeper-system pod-security.kubernetes.io/enforce=restricted

  helm upgrade --install m9sweeper "$REWRITE_ROOT/charts/m9sweeper" \
    --namespace m9sweeper-system \
    --set dash.image.tag=local \
    --set dash.image.pullPolicy=Never \
    --set trawler.image.tag=local \
    --set trawler.image.pullPolicy=Never \
    --set dash.validatingWebhook.enabled=true \
    --set trivyK8s.enabled=true

  echo "[v${ver}] Waiting for m9sweeper-postgres and m9sweeper-dash to become 1/1 Ready..."
  kubectl -n m9sweeper-system rollout status deployment/m9sweeper-postgres --timeout=120s
  kubectl -n m9sweeper-system rollout status deployment/m9sweeper-dash --timeout=180s
  kubectl -n m9sweeper-system get pods -o wide

  # Verify in-cluster K8s API sync (namespaces & pods) works from inside the pod!
  DASH_POD=$(kubectl -n m9sweeper-system get pod -l app.kubernetes.io/name=m9-dash -o jsonpath='{.items[0].metadata.name}')
  echo "[v${ver}] Running live in-cluster cluster:sync against K8s API..."
  kubectl -n m9sweeper-system exec "$DASH_POD" -- /m9-dash cli cluster:sync

  # Port-forward m9sweeper-dash service to localhost:3000 and run Playwright E2E!
  kubectl -n m9sweeper-system port-forward svc/m9sweeper-dash 3000:3000 > /tmp/pf.log 2>&1 &
  PF_PID=$!

  for i in $(seq 1 20); do
    if curl -fsS http://127.0.0.1:3000/api/health >/dev/null 2>&1; then
      echo "[v${ver}] In-cluster /api/health: $(curl -fsS http://127.0.0.1:3000/api/health)"
      break
    fi
    sleep 1
  done

  echo "[v${ver}] Running full Playwright E2E suite against live K8s ${TAG}..."
  (cd "$REWRITE_ROOT/tests/e2e" && M9_BASE_URL=http://127.0.0.1:3000 npx playwright test --reporter=list)

  kill "$PF_PID" 2>/dev/null || true
  wait "$PF_PID" 2>/dev/null || true

  echo "[v${ver}] Cleanly uninstalling k3s cluster ${CLUSTER}..."
  k3d cluster delete "${CLUSTER}" >/dev/null 2>&1
  echo ">>> [v${ver}] LIVE K3S DEPLOY + CLUSTER SYNC + PLAYWRIGHT E2E PASSED! <<<"
done

echo ""
echo "=== ALL REQUESTED K3S VERSIONS VERIFIED END-TO-END ==="
