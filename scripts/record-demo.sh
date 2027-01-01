#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="${REPO_ROOT:-$(cd "${SCRIPT_DIR}/.." && pwd)}"
TARGET_DIR="${CARGO_TARGET_DIR:-${REPO_ROOT}/target}"

cd "$REPO_ROOT"
if command -v systemctl >/dev/null 2>&1; then
  systemctl start docker >/dev/null 2>&1 || true
fi
docker compose -f docker/compose.yaml up -d postgres

export DATABASE_URL="${DATABASE_URL:-postgres://m9sweeper:m9sweeper_dev_password@127.0.0.1:5432/m9sweeper}"
export SERVER_BASE_URL="${SERVER_BASE_URL:-http://127.0.0.1:3000}"

node docs/build.mjs --check && node docs/build.mjs
(cd frontend && npm run build)

if [[ "$(id -u)" -eq 0 && -n "${BUILD_USER:-}" ]]; then
  su - "$BUILD_USER" -c "source \$HOME/.cargo/env && cd '$REPO_ROOT' && CARGO_TARGET_DIR='$TARGET_DIR' cargo build --release --target x86_64-unknown-linux-musl -p m9-dash"
else
  CARGO_TARGET_DIR="$TARGET_DIR" cargo build --release --target x86_64-unknown-linux-musl -p m9-dash
fi
BIN="${TARGET_DIR}/x86_64-unknown-linux-musl/release/m9-dash"

"$BIN" cli database:wait
"$BIN" cli database:migrate
"$BIN" cli demo:seed

"$BIN" serve > /tmp/m9-demo-dash.log 2>&1 &
PID=$!
trap 'kill "$PID" 2>/dev/null || true' EXIT

for i in $(seq 1 20); do
  if curl -fsS http://127.0.0.1:3000/api/health >/dev/null 2>&1; then
    break
  fi
  sleep 1
done

node "${REPO_ROOT}/docs/scripts/record-demo.mjs"
ls -lh "${REPO_ROOT}/docs/assets/m9sweeper-v2-demo.gif" "${REPO_ROOT}/docs/static/images/generated/"
