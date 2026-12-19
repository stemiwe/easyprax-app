#!/bin/bash
# Build the easyPrax 2 Linux AppImage + .deb on an Ubuntu 22.04 (jammy, glibc 2.35) base,
# so they run on 22.04 and newer (the host, Ubuntu 26.04, links against glibc 2.43).
#
# No sudo, no containers: an ubuntu-base 22.04 rootfs in $JAMMY_ROOT (default ~/.local/jammy-build)
# entered with an unprivileged user namespace (`unshare -r -m`) + chroot. Idempotent: sets the rootfs
# up on the first run (~2.6 GB), then builds. Rust target dir: target/jammy (host target/ untouched);
# client/node_modules is reused from the host (its native modules need glibc <= 2.28).
#
# Usage: client/scripts/build-linux-jammy.sh            build
#        client/scripts/build-linux-jammy.sh --shell    shell inside the rootfs (debugging)
# Output: target/jammy/release/bundle/{appimage,deb}/
set -euo pipefail

JAMMY_ROOT=${JAMMY_ROOT:-$HOME/.local/jammy-build}
RF=$JAMMY_ROOT/rootfs
PROJ=$(cd "$(dirname "$0")/../.." && pwd)
NODE_VERSION=${NODE_VERSION:-v26.13.1}
BASE_URL=https://cdimage.ubuntu.com/ubuntu-base/releases/22.04/release
BASE_TAR=ubuntu-base-22.04.5-base-amd64.tar.gz
# dictation (crate easyprax-speech): whisper.cpp needs cmake + libclang (bindgen), the microphone libasound2-dev
DICTATION_PKGS="cmake libclang-dev libasound2-dev"
PKGS="build-essential curl ca-certificates file perl pkg-config xz-utils git
      libwebkit2gtk-4.1-dev libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev $DICTATION_PKGS"

# --- inside the user namespace: mount and chroot ---------------------------------------
if [ "${1:-}" = "--ns" ]; then
  shift
  mount --rbind /dev "$RF/dev"
  mount -t proc proc "$RF/proc"
  mount --rbind /sys "$RF/sys"
  mkdir -p "$RF$PROJ"
  mount --bind "$PROJ" "$RF$PROJ"
  cp -L /etc/resolv.conf "$RF/etc/resolv.conf"
  exec chroot "$RF" /usr/bin/env -i HOME=/root TERM="${TERM:-dumb}" LANG=C.UTF-8 PROJ="$PROJ" \
    PATH=/root/.cargo/bin:/opt/node/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    /bin/bash "$@"
fi

in_root() { unshare -r -m --fork --pid "$0" --ns "$@"; }

# --- rootfs setup (once) ------------------------------------------------------------------
if [ ! -e "$RF/.ready" ]; then
  echo ">> setting up jammy rootfs in $RF"
  mkdir -p "$JAMMY_ROOT"
  if [ ! -e "$JAMMY_ROOT/$BASE_TAR" ]; then
    curl -fsSL -o "$JAMMY_ROOT/$BASE_TAR.part" "$BASE_URL/$BASE_TAR"
    mv "$JAMMY_ROOT/$BASE_TAR.part" "$JAMMY_ROOT/$BASE_TAR"
  fi
  (cd "$JAMMY_ROOT" && curl -fsSL "$BASE_URL/SHA256SUMS" | grep " \*\?$BASE_TAR\$" | sha256sum -c -)
  if [ ! -e "$RF/etc/os-release" ]; then
    mkdir -p "$RF"
    tar -xzf "$JAMMY_ROOT/$BASE_TAR" -C "$RF"
  fi
  # Only uid 0 is mapped in the namespace: chown to other users fails with EINVAL. Make apt
  # run as root and turn chown/chgrp/dpkg-statoverride failures into no-ops (build-only rootfs).
  in_root -c '
    set -e
    echo "APT::Sandbox::User \"root\";" > /etc/apt/apt.conf.d/99sandbox
    for f in /usr/bin/dpkg-statoverride /usr/bin/chown /usr/bin/chgrp; do
      if [ ! -e "$f.real" ]; then
        dpkg-divert --local --rename --divert "$f.real" --add "$f" >/dev/null
      fi
      printf "#!/bin/sh\n%s.real \"\$@\" 2>/dev/null || true\n" "$f" > "$f"; chmod +x "$f"
    done
    export DEBIAN_FRONTEND=noninteractive
    apt-get update
    apt-get install -y --no-install-recommends '"$(echo $PKGS)"' || { dpkg --configure -a; apt-get install -y -f; }
    dpkg --audit
    [ -x /root/.cargo/bin/rustup ] || curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
    if [ ! -x /opt/node/bin/node ]; then
      cd /opt && curl -fsSL https://nodejs.org/dist/'"$NODE_VERSION"'/node-'"$NODE_VERSION"'-linux-x64.tar.xz | tar -xJ --no-same-owner
      ln -sfn node-'"$NODE_VERSION"'-linux-x64 /opt/node
    fi
  '
  touch "$RF/.ready"
fi

# rootfs made before dictation existed: add its packages once
in_root -c 'dpkg -s '"$DICTATION_PKGS"' >/dev/null 2>&1 || { export DEBIAN_FRONTEND=noninteractive; apt-get update; apt-get install -y --no-install-recommends '"$DICTATION_PKGS"'; }'

if [ "${1:-}" = "--shell" ]; then in_root -c 'cd "$PROJ"; exec bash -i'; fi

# --- build -----------------------------------------------------------------------------------
echo ">> building in jammy rootfs (glibc $(in_root -c 'ldd --version | head -1 | grep -o "[0-9.]*$"'))"
in_root -c '
  set -euo pipefail
  rustup update stable --no-self-update >/dev/null 2>&1 || true
  cd "$PROJ/client"
  [ -d node_modules ] || npm ci
  export CARGO_TARGET_DIR="$PROJ/target/jammy" APPIMAGE_EXTRACT_AND_RUN=1
  npx tauri build --bundles appimage,deb
'
echo ">> done:"
ls -la "$PROJ"/target/jammy/release/bundle/appimage/*.AppImage "$PROJ"/target/jammy/release/bundle/deb/*.deb
