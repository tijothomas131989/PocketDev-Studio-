# ADR 0001: Clean Architecture layers enforced by tooling

**Status:** Accepted (milestone 0.1)

## Context
The roadmap groups crates by feature but defines no dependency direction. Without one,
UI code drifts into talking to SQLite directly, and the core starts depending on Tokio,
which blocks the web (WASM) target.

## Decision
Five layers (domain, application, infrastructure, presentation, platform) plus
composition roots in `apps/`. The layer is the crate's folder. `cargo xtask check-layers`
reads `cargo metadata` and fails on:
- an internal dependency that points outward;
- a third-party crate in domain or application that is not allowlisted;
- a crate outside `crates/platform` that does not inherit the workspace lints (which forbid `unsafe`).

The rule runs in CI on every push.

## Consequences
- Use cases compile for every target, including wasm32, and are testable with fakes.
- Adding a dependency to the core is a visible, reviewable change to the allowlist.
