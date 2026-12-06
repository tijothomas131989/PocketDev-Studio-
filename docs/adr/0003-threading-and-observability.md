# ADR 0003: Command → Snapshot threading model and redact-before-store logging

**Status:** Accepted (milestone 0.3)

## Context
Constitution law 5 forbids blocking the UI thread. Law 7 requires deterministic
cleanup. The constitution also requires zero secrets in logs. The web target has a single
thread and no `SystemTime`, so these mechanisms must not depend on Tokio or
platform APIs in the core.

## Decision
1. **Ports, not runtimes, in the core.** `pd-ports` defines `Executor`,
   `SnapshotSink<S>`, `LogReader` and a std-only `CancellationToken` with
   `with_cancellation`. Tokio appears only in `pd-runtime-exec` (native). The web
   uses `wasm_bindgen_futures::spawn_local`.
2. **One-way data flow.** The UI calls `AppController::dispatch(AppCommand)`, which
   returns immediately. Use cases run on the executor and publish immutable
   `AppSnapshot`s with a monotonically increasing `revision`. The Slint sink computes
   the view model on the publishing thread, posts it with
   `slint::invoke_from_event_loop`, and drops stale revisions.
3. **Shutdown.** Every spawned task races the executor's shutdown token.
   `TokioExecutor::shutdown(timeout)` cancels, then joins workers. Composition roots
   call it after the event loop exits.
4. **Redact before store.** A single `tracing` layer formats each event, runs
   `pd_core::redact`, then writes to a bounded in-memory `LogRing` and the console.
   No sink ever receives unredacted text. Panics are routed through the same layer.
   Third-party targets are capped at WARN so they cannot crowd out PocketDev records.
5. **`tracing` is allowed in the application layer.** It is a pure facade (no I/O)
   and compiles on every target. Subscribers live only in infrastructure.

## Consequences
- The startup self-check exercises the whole pipeline on the user's device:
  executor latency, the redaction corpus, a probe log line with a synthetic secret,
  and clock plausibility.
- Android logcat and Apple unified logging need FFI, so they will arrive as
  `crates/platform/*` sinks. Until then those platforms log to the ring and stderr.
- Over-redaction (for example `max_tokens=…`) is accepted. Leaking a secret is not.
