#!/usr/bin/env bash
# Installs and starts the packages of build-linux.sh on clean systems, and keeps a screenshot of each window.
# Needs a running Docker engine. Usage: ./scripts/linux-packages.sh [image...]
set -euo pipefail
cd "$(dirname "$0")/.."

shots=target/linux-packages
mkdir -p "$shots"
# The digests keep each run on the same images. `docker buildx imagetools inspect <image>` shows the newest ones.
[ $# -gt 0 ] || set -- \
  ubuntu:24.04@sha256:541f4bc68ba6724c7bbf055e3f8e9fd1be134f690a5521a22e7904249ed82f09 \
  ubuntu:26.04@sha256:a8417def3fc37c2d8cf513fe69ef871d415a45a27847779fae461c5047710edd \
  debian:13@sha256:db311a288aef4e4e0a3c2c1de9a948150774c7a16ac449fc117c899faff8902c \
  fedora:43@sha256:f01112b9a1f1d0504ad962d9adfa401425033f8ab067e0a821904ebdde5b8ca5 \
  fedora:44@sha256:15da97ed9aa94dd3d92c3925eb89520f6c80e07ea7ee24cba848d1f8b6912b3e
failed=0
for image in "$@"; do
  echo "== $image"
  name="${image%@*}"
  docker run --rm -i -v "$PWD/target/release/bundle":/bundle:ro -v "$PWD/$shots":/shots -e NAME="${name//:/-}" "$image" bash -s <<'IN' || failed=1
set -euo pipefail
if command -v dnf >/dev/null; then
  kind=rpm
  dnf install -yq /bundle/rpm/*.rpm >/dev/null
  dnf install -yq --setopt=install_weak_deps=False xorg-x11-server-Xvfb xorg-x11-xauth dbus-daemon ImageMagick desktop-file-utils file which >/dev/null
  remove() { dnf remove -yq --no-autoremove crewdy >/dev/null; }
else
  kind=deb
  export DEBIAN_FRONTEND=noninteractive
  apt-get update -qq
  apt-get install -yqq /bundle/deb/*.deb >/dev/null
  apt-get install -yqq --no-install-recommends xvfb xauth dbus-x11 imagemagick desktop-file-utils file >/dev/null
  remove() { apt-get remove -yqq crewdy >/dev/null; }
fi

desktop-file-validate /usr/share/applications/Crewdy.desktop
cat /usr/share/applications/Crewdy.desktop
if ldd /usr/bin/crewdy | grep "not found"; then exit 1; fi

# Starts a package on an empty data folder. It must still run after 15 seconds, with something in its window.
start() {
  local name=$1
  shift
  export XDG_DATA_HOME=$(mktemp -d)
  NAME="$NAME-$name" xvfb-run -a -s "-screen 0 1280x800x24" dbus-run-session -- bash -c '
    set -e
    "$@" & app=$!
    sleep 15
    kill -0 "$app"
    import -window root "/shots/$NAME.png"
    kill "$app"
  ' start "$@"
  [ -f "$XDG_DATA_HOME/crewdy/crewdy.db" ]
  [ "$(identify -format %k "/shots/$NAME-$name.png")" -gt 50 ]
  echo "$name starts"
}
start "$kind" crewdy
# A container has no FUSE, so the AppImage unpacks itself first.
cp /bundle/appimage/*.AppImage /tmp/crewdy.AppImage
chmod +x /tmp/crewdy.AppImage
remove
start appimage env APPIMAGE_EXTRACT_AND_RUN=1 /tmp/crewdy.AppImage
IN
done
exit "$failed"
