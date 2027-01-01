#!/usr/bin/env bash
set -euo pipefail

echo "=== m9sweeper v2 WSL 2 (Ubuntu 24.04) Bootstrap ==="

sudo apt-get update
sudo apt-get install -y \
  build-essential \
  ca-certificates \
  curl \
  git \
  gnupg \
  jq \
  lsb-release \
  musl-tools \
  pkg-config \
  unzip

# 1. Docker Engine CE (native Linux, zero Docker Desktop license overhead)
if ! command -v docker >/dev/null 2>&1; then
  echo "Installing Docker Engine CE..."
  curl -fsSL https://get.docker.com | sudo sh
  sudo usermod -aG docker "$USER"
fi

# 2. Rust toolchain (pinned 1.100.1 + musl target)
if ! command -v rustup >/dev/null 2>&1; then
  echo "Installing rustup..."
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain 1.100.1
fi
# shellcheck disable=SC1091
source "$HOME/.cargo/env"
rustup toolchain install 1.100.1 --component rustfmt --component clippy
rustup target add x86_64-unknown-linux-musl

echo "Installing cargo-audit, cargo-deny, sqlx-cli..."
cargo install --locked cargo-audit cargo-deny
cargo install --locked sqlx-cli --no-default-features --features postgres,rustls

# 3. Node.js 24 LTS
if ! command -v node >/dev/null 2>&1; then
  echo "Installing Node.js 24..."
  curl -fsSL https://deb.nodesource.com/setup_24.x | sudo -E bash -
  sudo apt-get install -y nodejs
fi

# 4. kubectl
if ! command -v kubectl >/dev/null 2>&1; then
  echo "Installing kubectl..."
  KUBECTL_VER="$(curl -fsSL https://dl.k8s.io/release/stable.txt)"
  curl -fsSLo /tmp/kubectl "https://dl.k8s.io/release/${KUBECTL_VER}/bin/linux/amd64/kubectl"
  sudo install -m 0755 /tmp/kubectl /usr/local/bin/kubectl
  rm -f /tmp/kubectl
fi

# 5. Helm
if ! command -v helm >/dev/null 2>&1; then
  echo "Installing Helm..."
  curl -fsSL https://raw.githubusercontent.com/helm/helm/main/scripts/get-helm-3 | bash
fi

# 6. k3d & kind
if ! command -v k3d >/dev/null 2>&1; then
  echo "Installing k3d..."
  curl -fsSL https://raw.githubusercontent.com/k3d-io/k3d/main/install.sh | bash
fi

if ! command -v kind >/dev/null 2>&1; then
  echo "Installing kind..."
  curl -fsSLo /tmp/kind https://kind.sigs.k8s.io/dl/latest/kind-linux-amd64
  sudo install -m 0755 /tmp/kind /usr/local/bin/kind
  rm -f /tmp/kind
fi

# 7. kubeconform
if ! command -v kubeconform >/dev/null 2>&1; then
  echo "Installing kubeconform..."
  curl -fsSL https://github.com/yannh/kubeconform/releases/latest/download/kubeconform-linux-amd64.tar.gz \
    | sudo tar -xz -C /usr/local/bin kubeconform
fi

# 8. Trivy
if ! command -v trivy >/dev/null 2>&1; then
  echo "Installing Trivy..."
  curl -fsSL https://raw.githubusercontent.com/aquasecurity/trivy/main/contrib/install.sh | sudo sh -s -- -b /usr/local/bin
fi

echo ""
echo "=== Bootstrap complete! ==="
echo "Start a new WSL shell (or run 'newgrp docker') so docker group membership takes effect."
