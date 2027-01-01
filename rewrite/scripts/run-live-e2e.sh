#!/usr/bin/env bash
set -euo pipefail

cd /mnt/c/Users/jacob/projects/m9sweeper/rewrite
systemctl start docker || true
docker compose -f docker/compose.yaml up -d

export DATABASE_URL="postgres://m9sweeper:m9sweeper_dev_password@127.0.0.1:5432/m9sweeper"
export SMTP_HOST="127.0.0.1"
export SMTP_PORT="1025"
export SERVER_BASE_URL="http://127.0.0.1:3000"
export CARGO_TARGET_DIR="/home/jacob/.m9-target"

echo "=== 1. Building m9-dash ==="
su - jacob -c "source \$HOME/.cargo/env && cd /mnt/c/Users/jacob/projects/m9sweeper/rewrite && CARGO_TARGET_DIR=/home/jacob/.m9-target cargo build -p m9-dash"

BIN="/home/jacob/.m9-target/debug/m9-dash"

echo "=== 2. Running 49-table database:migrate + demo:seed against live PostgreSQL 19 ==="
"$BIN" cli database:wait
"$BIN" cli database:migrate
"$BIN" cli demo:seed

echo "=== 2b. Running live PostgreSQL 19 EXPLAIN index verification (28 hot-path queries) ==="
su - jacob -c "source \$HOME/.cargo/env && cd /mnt/c/Users/jacob/projects/m9sweeper/rewrite && CARGO_TARGET_DIR=/home/jacob/.m9-target DATABASE_URL=$DATABASE_URL cargo test -p m9-dash --test postgres_integration -- --ignored"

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

echo "=== 4. Running full Playwright E2E suite in Chromium ==="
if [[ -z "${OLLAMA_URL:-}" ]]; then
  WIN_HOST=$(ip route show default | awk '{print $3}' || true)
  if curl -fsS --max-time 2 http://127.0.0.1:11434/api/tags >/dev/null 2>&1; then
    export OLLAMA_URL="http://127.0.0.1:11434"
  elif [[ -n "$WIN_HOST" ]] && curl -fsS --max-time 2 "http://${WIN_HOST}:11434/api/tags" >/dev/null 2>&1; then
    export OLLAMA_URL="http://${WIN_HOST}:11434"
  fi
fi
export OLLAMA_MODEL="${OLLAMA_MODEL:-qwen3.5:4b}"
echo "Detected OLLAMA_URL=${OLLAMA_URL:-none} (model=${OLLAMA_MODEL})"
cd /mnt/c/Users/jacob/projects/m9sweeper/rewrite/tests/e2e
M9_BASE_URL=http://127.0.0.1:3000 npx playwright test --reporter=list
