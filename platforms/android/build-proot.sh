#!/usr/bin/env bash
# Stage 4.3: builds proot (Termux's fork) and talloc from pinned sources for
# one Android ABI, and puts them in jniLibs as lib*.so files, so the
# installer extracts them to nativeLibraryDir: the one app location Android
# 10+ lets an app execute from (ADR 0009).
#
#   libproot.so         <- src/proot, talloc linked in statically
#   libproot-loader.so  <- src/loader/loader (unbundled: proot finds it
#                          through PROOT_LOADER, never by extracting a copy
#                          into app storage, which W^X would refuse to run)
#
# No 32-bit loader: only 64-bit guests are supported (and the arm64 compiler
# cannot build it). No libandroid-shmem: guests get proot's own --sysvipc.
#
# Licences: proot is GPL-2.0, talloc LGPL-3.0. The exact sources are named
# below and in THIRD_PARTY_SOURCES.md (the source offer).
#
# Usage: platforms/android/build-proot.sh <abi> <jniLibs dir>
#   abi: arm64-v8a | x86_64. Needs ANDROID_NDK_HOME, curl, git, python3, make.
#   abi `host`: the same sources for this Linux machine with its own `cc`,
#   into <dir>/host/proot, for CI's tests (a system proot differs from
#   release to release: 5.1 leaks statx, 5.4 failed every command on
#   GitHub's runner). The loader stays inside proot there.
set -euo pipefail

PROOT_REPO=https://github.com/termux/proot
PROOT_COMMIT=c0b2d098469a64a88c0a7e240b1a1dc252988cdb # tag v5.1.107.104
PROOT_VERSION=5.1.107.104
TALLOC_VERSION=2.5.0
TALLOC_SHA256=912afa237510ae542a7733998eb18a12bcda35ab6729c8e2ddb43e8d0ebab007
API=26

ABI="$1"
DEST="$2/$ABI"
case "$ABI" in
  arm64-v8a) TRIPLE=aarch64-linux-android ;;
  x86_64) TRIPLE=x86_64-linux-android ;;
  host) TRIPLE= ;;
  *) echo "unsupported ABI: $ABI" >&2; exit 1 ;;
esac
if [ "$ABI" = host ]; then
  CC="$(command -v cc)"
  AR="$(command -v ar)"
  CROSS=()
else
  NDK="${ANDROID_NDK_HOME:?set ANDROID_NDK_HOME}"
  TC="$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin"
  CC="$TC/$TRIPLE$API-clang"
  AR="$TC/llvm-ar"
  CROSS=(--cross-compile --cross-answers=cross-answers.txt)
fi
test -x "$CC" || { echo "no compiler at $CC" >&2; exit 1; }
WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

echo "── talloc $TALLOC_VERSION ($ABI)"
curl -fsSL "https://www.samba.org/ftp/talloc/talloc-$TALLOC_VERSION.tar.gz" -o "$WORK/talloc.tar.gz"
echo "$TALLOC_SHA256  $WORK/talloc.tar.gz" | sha256sum -c --quiet
tar -xzf "$WORK/talloc.tar.gz" -C "$WORK"
(
  cd "$WORK/talloc-$TALLOC_VERSION"
  # Cross-compiling: waf cannot run test programs, so it is told the
  # answers (as Termux's recipe does).
  cat > cross-answers.txt <<'EOF'
Checking uname sysname type: "Linux"
Checking uname machine type: "dontcare"
Checking uname release type: "dontcare"
Checking uname version type: "dontcare"
Checking simple C program: OK
building library support: OK
Checking for large file support: OK
Checking for -D_FILE_OFFSET_BITS=64: OK
Checking for WORDS_BIGENDIAN: OK
Checking for C99 vsnprintf: OK
Checking for HAVE_SECURE_MKSTEMP: OK
rpath library support: OK
-Wl,--version-script support: FAIL
Checking correct behavior of strtoll: OK
Checking correct behavior of strptime: OK
Checking for HAVE_IFACE_GETIFADDRS: OK
Checking for HAVE_IFACE_IFCONF: OK
Checking for HAVE_IFACE_IFREQ: OK
Checking getconf LFS_CFLAGS: OK
Checking for large file support without additional flags: OK
Checking for working strptime: OK
Checking for HAVE_SHARED_MMAP: OK
Checking for HAVE_MREMAP: OK
Checking for HAVE_INCOHERENT_MMAP: OK
Checking getconf large file support flags work: OK
EOF
  CC="$CC" AR="$AR" ./configure --prefix="$WORK/talloc-prefix" --disable-rpath \
    --disable-python "${CROSS[@]}" > "$WORK/talloc-configure.log" 2>&1 \
    || { tail -40 "$WORK/talloc-configure.log"; exit 1; }
  make -j"$(nproc)" > "$WORK/talloc-make.log" 2>&1 || { tail -40 "$WORK/talloc-make.log"; exit 1; }
  mkdir -p "$WORK/talloc/lib" "$WORK/talloc/include"
  # With libreplace's objects: talloc calls its stand-ins (such as
  # rep_memset_explicit) for what Bionic lacks.
  "$AR" rcs "$WORK/talloc/lib/libtalloc.a" bin/default/talloc*.o \
    $(find bin/default/lib/replace -name '*.o' ! -path '*/test/*')
  cp talloc.h "$WORK/talloc/include/"
)

echo "── proot $PROOT_VERSION ($ABI)"
git clone -q "$PROOT_REPO" "$WORK/proot"
git -C "$WORK/proot" checkout -q "$PROOT_COMMIT"
test "$(git -C "$WORK/proot" rev-parse HEAD)" = "$PROOT_COMMIT"
# The ashmem extension calls strcmp and memset without <string.h>, which
# the NDK's clang refuses (an error, not a warning). The one patch made to
# the pinned source; THIRD_PARTY_SOURCES.md names it.
ASHMEM="$WORK/proot/src/extension/ashmem_memfd/ashmem_memfd.c"
grep -q '<string.h>' "$ASHMEM" || sed -i '1i #include <string.h>' "$ASHMEM"
if [ "$ABI" = host ]; then
  CPPFLAGS="-I$WORK/talloc/include -DVERSION=\\\"$PROOT_VERSION\\\"" \
  LDFLAGS="-L$WORK/talloc/lib" \
    make -C "$WORK/proot/src" -j"$(nproc)" proot HAS_LOADER_32BIT=
  mkdir -p "$DEST"
  cp "$WORK/proot/src/proot" "$DEST/proot"
  echo "── $DEST/proot: $("$DEST/proot" --version | grep -o '[0-9][0-9.]*' | head -n 1)"
  exit 0
fi
# CPPFLAGS and LDFLAGS through the environment: the makefile appends to
# them (`LDFLAGS += -ltalloc`), which command-line values would replace.
# Bionic has no ARG_MAX (Termux's recipe defines it too).
# PROOT_UNBUNDLE_LOADER: a path that does not exist, so the loader comes
# only from PROOT_LOADER. HAS_LOADER_32BIT emptied: no 32-bit loader.
CPPFLAGS="-I$WORK/talloc/include -DARG_MAX=131072 -DVERSION=\\\"$PROOT_VERSION\\\"" \
LDFLAGS="-L$WORK/talloc/lib" \
  make -C "$WORK/proot/src" -j"$(nproc)" proot \
    CC="$CC" LD="$CC" STRIP="$TC/llvm-strip" OBJCOPY="$TC/llvm-objcopy" \
    PROOT_UNBUNDLE_LOADER=/pocketdev/loader-from-PROOT_LOADER HAS_LOADER_32BIT=

mkdir -p "$DEST"
cp "$WORK/proot/src/proot" "$DEST/libproot.so"
cp "$WORK/proot/src/loader/loader" "$DEST/libproot-loader.so"
"$TC/llvm-strip" "$DEST/libproot.so"
chmod 755 "$DEST/libproot.so" "$DEST/libproot-loader.so"
echo "── $DEST"
ls -l "$DEST"/libproot*.so
"$TC/llvm-readelf" -h "$DEST/libproot.so" | grep -E "Machine|Type"
echo "libproot.so needs: $("$TC/llvm-readelf" -d "$DEST/libproot.so" | grep -oE 'NEEDED.*' | tr '\n' ' ')"
if "$TC/llvm-readelf" -d "$DEST/libproot.so" | grep -q "libtalloc"; then
  echo "talloc must be linked statically" >&2
  exit 1
fi
