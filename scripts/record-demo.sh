#!/usr/bin/env bash
set -euo pipefail

cd /mnt/c/Users/jacob/projects/m9sweeper/rewrite
systemctl start docker || true
docker compose -f docker/compose.yaml up -d

export DATABASE_URL="postgres://m9sweeper:m9sweeper_dev_password@127.0.0.1:5432/m9sweeper"
export SERVER_BASE_URL="http://127.0.0.1:3000"
su - jacob -c "source \$HOME/.cargo/env && cd /mnt/c/Users/jacob/projects/m9sweeper/rewrite && CARGO_TARGET_DIR=/home/jacob/.m9-target cargo build --release --target x86_64-unknown-linux-musl -p m9-dash"
BIN="/home/jacob/.m9-target/x86_64-unknown-linux-musl/release/m9-dash"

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

node /mnt/c/Users/jacob/projects/m9sweeper/rewrite/docs/scripts/record-demo.mjs
ls -lh /mnt/c/Users/jacob/projects/m9sweeper/rewrite/docs/assets/m9sweeper-v2-demo.gif /mnt/c/Users/jacob/projects/m9sweeper/rewrite/docs/static/images/generated/
