# Third-party programs shipped as binaries: sources

The Android app ships two programs that are not Rust crates. They are built
in CI from exactly these sources by `platforms/android/build-proot.sh`. On
request, we provide the complete corresponding source code for at least
three years from the release that shipped them.

| Program | Licence | Source | Pinned |
|---|---|---|---|
| proot (Termux's fork), as `libproot.so` and `libproot-loader.so` | GPL-2.0-or-later | https://github.com/termux/proot | tag `v5.1.107.104`, commit `c0b2d098469a64a88c0a7e240b1a1dc252988cdb` |
| talloc, linked into `libproot.so` | LGPL-3.0-or-later | https://www.samba.org/ftp/talloc/talloc-2.5.0.tar.gz | SHA-256 `912afa237510ae542a7733998eb18a12bcda35ab6729c8e2ddb43e8d0ebab007` |

Build changes: proot is built with its loader outside the program
(`PROOT_UNBUNDLE_LOADER`), without a 32-bit loader, with `-DARG_MAX=131072`,
and with talloc linked statically. One change to proot's source, for the
Android builds: `#include <string.h>` is added at the top of
`src/extension/ashmem_memfd/ashmem_memfd.c`, which calls `strcmp` and
`memset` without declaring them. talloc is not modified. The script
and its flags are in this repository, so the binaries can be rebuilt.

Because talloc is linked statically (LGPL-3.0 §4), the object files needed to
relink `libproot.so` with a modified talloc are produced by the same script.
