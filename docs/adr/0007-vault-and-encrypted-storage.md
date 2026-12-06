# ADR 0007: Vault key wrapping and encrypted storage

- Status: Accepted (milestone 0.7)
- Context: FOUNDATION_PLAN §1.2 #13 (SQLCipher, FTS5 and `sqlite-vec` on five targets) and #14
  (the Android Keystore cannot export keys), §1.3 (web storage), §3 milestone 0.7.

## Decision

1. **One database stack on every native target.** `rusqlite` 0.43 with
   `bundled-sqlcipher-vendored-openssl`: SQLCipher 4.20 (SQLite 3.54.1) and OpenSSL are built
   from source, so Android, iOS, Windows and macOS need no system libraries. FTS5 is enabled by
   the bundled build. `sqlite-vec` 0.1.9 is compiled in and registered with
   `sqlite3_auto_extension`, because mobile platforms forbid loading extensions from files.
   That registration is the stack's only `unsafe` block. It lives in the platform crate
   `pd-platform-sqlite`, declares the real C signature (the `sqlite-vec` crate declares `fn()`,
   which needs a transmute), and has a written safety argument.
2. **Raw random keys, opened with checks.** The database key is a random 256-bit key passed to
   SQLCipher as `x'…'`, so no passphrase KDF runs at open. Opening:
   - checks `cipher_version`, to refuse a build that linked plain SQLite;
   - reads `sqlite_master`, which turns a wrong key into a clear "key does not match" error
     (`NotADatabase`). A wrong key is never "fixed" by recreating the file;
   - requires WAL mode;
   - sets `synchronous = FULL` (a write is on disk when the call returns);
   - applies migrations.
3. **Append-only migrations.** `MIGRATIONS` is an ordered list checked to be contiguous from 1.
   Each step runs in a transaction that also sets `PRAGMA user_version`. A file whose version
   is newer than the build's is refused (`NewerSchema`) rather than written by an older
   schema.
4. **Key wrapping behind one port** (`pd_ports::VaultPort`: `wrap`, `unwrap`, `info`). The data
   key is wrapped by a key the OS holds, and only the wrapped blob, `pocketdev.key`, is
   written. Its file format records which backend wrapped it.

   | Platform | Vault | Reported protection |
   |---|---|---|
   | Android | Keystore AES-256-GCM key, created non-exportable (JNI to `java.security`/`javax.crypto`; the Keystore picks the IV) | key held by the OS key store |
   | iOS, iPadOS | Keychain item (`AfterFirstUnlockThisDeviceOnly`, never synced) holding a KEK; AES-GCM in Rust | key held by the OS key store |
   | macOS | login Keychain item (never synced) holding a KEK; per-item access control needs a signed, entitled app (later) | key held by the OS key store |
   | Windows | DPAPI, current user, no UI | bound to your OS user account |
   | Linux (dev/CI) | KEK in a 0600 file | key file protected by file permissions only |

   Every backend binds the purpose ("database") into the wrapping (AAD or DPAPI entropy), so a
   blob for one purpose does not unwrap for another. Hardware backing is not claimed until a
   device check proves it.
5. **The key file never lies.**
   - A new key is wrapped, written atomically (temporary file, `fsync`, rename, directory
     `fsync`), read back and unwrapped before anything is encrypted with it.
   - If the key file is missing while the database exists, opening fails with "key file is
     missing" instead of creating a new, empty database next to unreadable data.
   - The data folder is private (0700 on Unix).
6. **Lazy, off the UI thread.** `LazyStore` opens the database on its first use, on whichever
   worker needs it (today the startup self-check), and remembers a failure rather than retrying
   in a loop.
7. **Web: IndexedDB plus a non-extractable WebCrypto key** (`pd-platform-web`).
   - Each value is AES-256-GCM sealed with a fresh IV, under one `CryptoKey` created with
     `extractable: false` and stored in IndexedDB as a key object. The browser refuses to
     export it.
   - Namespace and key are authenticated as associated data.
   - A write counts as done only when its IndexedDB transaction commits.
   - The store holds no JavaScript objects (it opens the database per operation), so it is
     `Send + Sync` like the native stores.
   - Limit: script in the app's own origin can still ask the browser to decrypt.
8. **Asynchronous probes.** `HealthProbe::run` now returns a future, so the web storage probe can
   do a real write, raw-record inspection, read and delete against IndexedDB. Native probes
   finish in one poll. `pd-app` contains panics both when a probe creates its future and while
   that future runs.

## Why

- A single SQL engine on all native targets means FTS5 and vector search behave the same
  everywhere, and the 0.8 settings and later project data use one code path.
- Key wrapping is the only pattern that works with the Android Keystore, and it gives every
  platform the same recovery story.
- Refusing to invent keys or downgrade schemas trades a visible error for silent data loss.

## Consequences

- Native builds compile OpenSSL, SQLCipher and `sqlite-vec` from C: the first build takes about
  80 s longer, and Android, iOS and Windows need their C toolchains (present on the CI runners).
- `cargo-deny` gained a licence exception scoped to `sqlcipher-src` ("blessing" for SQLite and
  WTFPL for libtomcrypt, both permissive).
- `zeroize` joined the application layer's allowed crates, so a port can hand over key
  material that is wiped on drop.
- Settings are not stored yet: persisting the theme through this port is milestone 0.8.
- On Android and iOS the vaults run only inside the app. A device run of Diagnostics is the
  proof that the database opens there.
