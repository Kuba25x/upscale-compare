#!/usr/bin/env bash
set -euo pipefail

if [[ $# -eq 0 ]]; then
  echo "Usage: $0 <browser> [browser...]" >&2
  exit 2
fi

APT_CACHE_DIR="${PLAYWRIGHT_APT_CACHE_DIR:-$HOME/.cache/playwright-apt-archives}"
FIRST_ATTEMPT_TIMEOUT="${PLAYWRIGHT_DEPS_TIMEOUT_SECS:-180}"
RETRY_ATTEMPT_TIMEOUT="${PLAYWRIGHT_DEPS_RETRY_TIMEOUT_SECS:-300}"

# Keep downloaded .deb files across attempts and for actions/cache restoration.
sudo tee /etc/apt/apt.conf.d/99-playwright-ci.conf >/dev/null <<'EOF'
APT::Keep-Downloaded-Packages "true";
Acquire::Retries "3";
Acquire::http::Timeout "30";
Acquire::https::Timeout "30";
EOF

mkdir -p "$APT_CACHE_DIR"
shopt -s nullglob
cached_debs=("$APT_CACHE_DIR"/*.deb)
if (( ${#cached_debs[@]} > 0 )); then
  echo "Restoring ${#cached_debs[@]} cached .deb packages into /var/cache/apt/archives/"
  sudo cp -n "${cached_debs[@]}" /var/cache/apt/archives/ || true
fi

# Download browser binaries first (fast Playwright CDN; cached in ~/.cache/ms-playwright).
npx playwright install "$@"

run_install_deps() {
  local seconds="$1"
  shift
  # Run timeout as root so SIGTERM/SIGKILL can terminate apt-get cleanly if a mirror stalls.
  sudo env "PATH=$PATH" "HOME=$HOME" \
    timeout --foreground --kill-after=15s "${seconds}s" \
    npx playwright install-deps "$@"
}

switch_to_fallback_ubuntu_mirrors() {
  echo "Switching apt away from throttled cloud Ubuntu mirror to fallback mirrors..."
  if [[ -f /etc/apt/apt-mirrors.txt ]]; then
    sudo tee /etc/apt/apt-mirrors.txt >/dev/null <<'EOF'
http://archive.ubuntu.com/ubuntu/
http://us.archive.ubuntu.com/ubuntu/
http://mirrors.edge.kernel.org/ubuntu/
EOF
  fi
  if [[ -f /etc/apt/sources.list.d/ubuntu.sources ]]; then
    sudo sed -i -E 's#https?://([^/[:space:]]+\.)?(azure|ec2)\.archive\.ubuntu\.com/ubuntu#http://archive.ubuntu.com/ubuntu#g' \
      /etc/apt/sources.list.d/ubuntu.sources
  fi
  sudo rm -rf /var/lib/apt/lists/*
}

if ! run_install_deps "$FIRST_ATTEMPT_TIMEOUT" "$@"; then
  status=$?
  echo "playwright install-deps failed or timed out after ${FIRST_ATTEMPT_TIMEOUT}s (exit ${status}); retrying with fallback Ubuntu mirrors..." >&2
  sudo dpkg --configure -a || true
  switch_to_fallback_ubuntu_mirrors
  run_install_deps "$RETRY_ATTEMPT_TIMEOUT" "$@"
fi

# Save downloaded .deb packages for actions/cache so future runs avoid large apt fetches.
downloaded_debs=(/var/cache/apt/archives/*.deb)
if (( ${#downloaded_debs[@]} > 0 )); then
  cp -n "${downloaded_debs[@]}" "$APT_CACHE_DIR/" 2>/dev/null || true
  echo "Cached ${#downloaded_debs[@]} .deb packages in ${APT_CACHE_DIR}"
fi
