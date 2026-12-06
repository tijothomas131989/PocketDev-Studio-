# Contributing to PocketDev Studio

Source documents: `docs/FOUNDATION_PLAN.md` (architecture and milestone plan) and the
Engineering Constitution it is derived from.

## The working rhythm
1. **One milestone per session.** Never implement several stages at once.
2. Implement → `cargo xtask ci` → run the app on the stated targets → commit.
3. A milestone is complete only with real evidence: build, clippy, tests and runtime.
   Compilation is never completion.

## Architecture (enforced by `cargo xtask check-layers`)
```
crates/domain/          pure types and rules     → depends on nothing internal
crates/application/     use cases and port traits → domain
crates/infrastructure/  adapters (DB, crypto, …)  → domain, application, platform
crates/presentation/    Slint UI and presenters   → domain, application
crates/platform/        audited OS/FFI shims       → domain, application
apps/*                  composition roots          → any crate layer (not other apps, not xtask)
```
- Domain may only use `thiserror` and `serde`; application may also use the `tracing` facade (ADR 0003).
- `unsafe` is forbidden everywhere except `crates/platform/*`.
- The UI thread never blocks: workers send immutable snapshots to Slint.

## Constitution laws
1. Single source: one theme engine, one installer engine, one diagnostics engine, one DB.
2. **Stop the line:** a crash, freeze, secret leak or regression is fixed before any feature work.
3. Fix foundation bugs in the foundation (theme engine, layout engine, installer), never per screen.
4. Compilation is never completion (see above).
5. Zero main-thread blocking.
6. Transient overlays are never persisted.
7. Clean up every resource: PTYs, tasks, model weights, MCP pipes.

## Code rules
- Errors: return `pd_core::PdResult`; no `unwrap`/`expect`/`panic!` in production code.
- No secrets in errors, logs or tests: use `vault://` references. All logging goes through
  `tracing`; the subscriber redacts before storing (ADR 0003).
- UI code never awaits or blocks: call `AppController::dispatch` and render snapshots.
- Every background task must stop when the executor's shutdown token is cancelled.
- No hard-coded colors outside the theme engine.
- Every new crate inherits `[lints] workspace = true`.
- Tests live beside the code; core state machines get exhaustive tests.
