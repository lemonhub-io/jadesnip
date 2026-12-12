#!/bin/sh
set -eu

cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)
arch=$(dpkg --print-architecture)
deb="dist/jadesnip_${version}_${arch}.deb"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

install -Dm755 target/release/jadesnip "$stage/usr/bin/jadesnip"
ln -s jadesnip "$stage/usr/bin/screenshoot"
install -Dm644 packaging/io.github.lemonhub_io.jadesnip.desktop \
    "$stage/usr/share/applications/io.github.lemonhub_io.jadesnip.desktop"
install -Dm644 README.md "$stage/usr/share/doc/jadesnip/README.md"
install -d "$stage/DEBIAN" dist

cat > "$stage/DEBIAN/control" <<CONTROL
Package: jadesnip
Version: $version
Section: graphics
Priority: optional
Architecture: $arch
Maintainer: lemonhub-io <305792375+lemonhub-io@users.noreply.github.com>
Depends: libc6 (>= 2.34), libgcc-s1, libgtk-3-0 (>= 3.24), libgdk-pixbuf-2.0-0, libglib2.0-0, libcairo2
Conflicts: screenshoot
Replaces: screenshoot
Provides: screenshoot
Homepage: https://github.com/lemonhub-io/jadesnip
Description: JadeSnip desktop screenshot tool for Zorin OS on X11
 Capture a rectangle, freehand selection, window, or full desktop.
 Copy, save and annotate screenshots.
CONTROL

dpkg-deb --root-owner-group --build "$stage" "$deb"
