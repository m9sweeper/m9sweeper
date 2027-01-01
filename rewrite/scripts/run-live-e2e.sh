#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REWRITE_ROOT="${REWRITE_ROOT:-$(cd "${SCRIPT_DIR}/.." && pwd)}"
cd "$REWRITE_ROOT"

if command -v systemctl >/dev/null 2>&1; then
  systemctl start docker >/dev/null 2>&1 || true
fi
if [[ "${SKIP_COMPOSE:-0}" != "1" ]]; then
  docker compose -f docker/compose.yaml up -d postgres mailpit
fi

export DATABASE_URL="${DATABASE_URL:-postgres://m9sweeper:m9sweeper_dev_password@127.0.0.1:5432/m9sweeper}"
export SMTP_HOST="${SMTP_HOST:-127.0.0.1}"
export SMTP_PORT="${SMTP_PORT:-1025}"
export SERVER_BASE_URL="${SERVER_BASE_URL:-http://127.0.0.1:3000}"
export TOKIO_WORKER_THREADS="${TOKIO_WORKER_THREADS:-2}"
TARGET_DIR="${CARGO_TARGET_DIR:-${REWRITE_ROOT}/target}"

echo "=== 1. Building m9-dash ==="
if [[ "$(id -u)" -eq 0 && -d "/home/jacob/.cargo" ]]; then
  TARGET_DIR="${CARGO_TARGET_DIR:-/home/jacob/.m9-target}"
  su - jacob -c "source \$HOME/.cargo/env && cd '$REWRITE_ROOT' && CARGO_TARGET_DIR='$TARGET_DIR' CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2} cargo build -p m9-dash"
else
  CARGO_TARGET_DIR="$TARGET_DIR" CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" cargo build -p m9-dash
fi

BIN="${TARGET_DIR}/debug/m9-dash"

echo "=== 2. Running 49-table database:migrate + demo:seed against live PostgreSQL 19 ==="
"$BIN" cli database:wait
"$BIN" cli database:migrate
"$BIN" cli demo:seed

echo "=== 2b. Running live PostgreSQL 19 EXPLAIN index verification (28 hot-path queries) ==="
if [[ "$(id -u)" -eq 0 && -d "/home/jacob/.cargo" ]]; then
  su - jacob -c "source \$HOME/.cargo/env && cd '$REWRITE_ROOT' && CARGO_TARGET_DIR='$TARGET_DIR' DATABASE_URL='$DATABASE_URL' cargo test -p m9-dash --test postgres_integration -- --ignored"
else
  CARGO_TARGET_DIR="$TARGET_DIR" DATABASE_URL="$DATABASE_URL" cargo test -p m9-dash --test postgres_integration -- --ignored
fi

echo "=== 3. Starting live m9-dash server ==="
"$BIN" serve > /tmp/m9-dash.log 2>&1 &
DASH_PID=$!
trap 'kill "$DASH_PID" 2>/dev/null || true' EXIT

for i in $(seq 1 30); do
  if curl -fsS http://127.0.0.1:3000/api/health >/dev/null 2>&1; then
    echo "=== m9-dash HEALTHY ==="
    curl -fsS http://127.0.0.1:3000/api/health
    echo ""
    break
  fi
  sleep 1
done

echo "=== 4. Running full Playwright E2E suite in Chromium (workers=1) ==="
if [[ -z "${OLLAMA_URL:-}" && -z "${CI:-}" ]]; then
  WIN_HOST=$(ip route show default 2>/dev/null | awk '{print $3}' || true)
  if curl -fsS --max-time 2 http://127.0.0.1:11434/api/tags >/dev/null 2>&1; then
    export OLLAMA_URL="http://127.0.0.1:11434"
  elif [[ -n "$WIN_HOST" ]] && curl -fsS --max-time 2 "http://${WIN_HOST}:11434/api/tags" >/dev/null 2>&1; then
    export OLLAMA_URL="http://${WIN_HOST}:11434"
  fi
fi
export OLLAMA_MODEL="${OLLAMA_MODEL:-qwen3.5:4b}"
echo "Detected OLLAMA_URL=${OLLAMA_URL:-none} (model=${OLLAMA_MODEL})"
cd "$REWRITE_ROOT/tests/e2e"
M9_BASE_URL=http://127.0.0.1:3000 PLAYWRIGHT_WORKERS=1 npx playwright test --workers=1 --reporter=list
