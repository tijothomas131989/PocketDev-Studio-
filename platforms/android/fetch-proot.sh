#!/usr/bin/env bash
# Spike S1.1 (CI only): puts Termux's prebuilt proot into jniLibs as
# lib*.so files, so the installer extracts them to nativeLibraryDir, the one
# app location Android 10+ lets an app execute from.
#
# Spike shortcut: Termux's packages are used as they are (checked against the
# SHA-256 in Termux's package index). Stage 4 builds proot and talloc from
# pinned sources instead. proot is GPL-2.0 and talloc LGPL-3.0; these files
# go into CI test APKs only, never into a release.
#
#   libproot.so          <- usr/bin/proot (needs libtalloc.so)
#   libproot-loader.so   <- usr/libexec/proot/loader
#   libproot-loader32.so <- usr/libexec/proot/loader32 (when present)
#   libtalloc.so         <- usr/lib/libtalloc.so.2
#   libandroid-shmem.so  <- usr/lib/libandroid-shmem.so (System V shared memory
#                           emulation; proot's other dependency)
#
# Usage: platforms/android/fetch-proot.sh <abi> <jniLibs dir>   (abi: arm64-v8a | x86_64)
# Needs: curl, python3, dpkg-deb, patchelf, readelf.
set -euo pipefail

ABI="$1"
DEST="$2/$ABI"
case "$ABI" in
  arm64-v8a) ARCH=aarch64 ;;
  x86_64) ARCH=x86_64 ;;
  *) echo "unsupported ABI: $ABI" >&2; exit 1 ;;
esac
REPO=https://packages.termux.dev/apt/termux-main
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

curl -fsSL "$REPO/dists/stable/main/binary-$ARCH/Packages" -o "$WORK/Packages"

# Prints "<filename> <sha256> <version> <depends>" for one package.
entry() {
  python3 - "$WORK/Packages" "$1" <<'PY'
import sys
want = sys.argv[2]
for block in open(sys.argv[1], encoding="utf-8").read().split("\n\n"):
    f = dict(l.split(": ", 1) for l in block.splitlines() if ": " in l and not l.startswith(" "))
    if f.get("Package") == want:
        print(f["Filename"], f["SHA256"], f["Version"], f.get("Depends", "-").replace(" ", ""))
        break
else:
    sys.exit(f"{want} not in the index")
PY
}

fetch() {
  local pkg="$1" file sha version depends
  read -r file sha version depends < <(entry "$pkg")
  echo "$ARCH $pkg $version sha256=$sha depends=$depends"
  curl -fsSL "$REPO/$file" -o "$WORK/$pkg.deb"
  echo "$sha  $WORK/$pkg.deb" | sha256sum -c --quiet
  dpkg-deb -x "$WORK/$pkg.deb" "$WORK/root"
}

fetch proot
fetch libtalloc
fetch libandroid-shmem

P="$WORK/root/data/data/com.termux/files/usr"
mkdir -p "$DEST"
cp -L "$P/bin/proot" "$DEST/libproot.so"
cp -L "$P/libexec/proot/loader" "$DEST/libproot-loader.so"
if [ -f "$P/libexec/proot/loader32" ]; then
  cp -L "$P/libexec/proot/loader32" "$DEST/libproot-loader32.so"
fi
cp -L "$P/lib/libtalloc.so.2" "$DEST/libtalloc.so"
cp -L "$P/lib/libandroid-shmem.so" "$DEST/libandroid-shmem.so"

# Load talloc by the name it has in jniLibs, from the app's own folder
# (LD_LIBRARY_PATH), never from Termux's prefix.
patchelf --replace-needed libtalloc.so.2 libtalloc.so "$DEST/libproot.so"
patchelf --remove-rpath "$DEST/libproot.so"
patchelf --set-soname libtalloc.so "$DEST/libtalloc.so"
patchelf --remove-rpath "$DEST/libandroid-shmem.so"
chmod 755 "$DEST"/libproot*.so
echo "── $DEST"
ls -l "$DEST"
for f in "$DEST"/libproot.so "$DEST"/libtalloc.so "$DEST"/libandroid-shmem.so; do
  echo "$(basename "$f"): $(readelf -d "$f" | grep -oE "(NEEDED|RUNPATH|RPATH).*" | tr '\n' ' ')"
done
