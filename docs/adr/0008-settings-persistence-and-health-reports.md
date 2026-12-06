# ADR 0008: Settings persistence, incident history and health reports

- Status: Accepted (milestone 0.8)
- Context: FOUNDATION_PLAN §3 milestone 0.8 ("theme family/mode persisted through use case →
  port → DB; restored on cold start"); the roadmap's Every-Build Checklist, item
  "Diagnostics & Truthfulness" (separate CURRENT HEALTH from INCIDENT HISTORY; copy and export
  sanitised `.txt`/`.json` reports).

## Decision

1. **One record per concern, through `KeyValueStore`.**
   - Settings are stored in `settings` / `ui.v1`. All of them are in one record, so a save is
     one atomic write.
   - The format is UTF-8 `name=value` lines (`theme.family=arctic_cyan`, `theme.mode=light`,
     `motion.reduced=off`), written by `pd_app::settings`.
   - Unknown lines are ignored, so a newer version can add settings. A value this build cannot
     read falls back to that setting's default only, and is logged.
   - A new format gets a new key; the stored form has a test that pins it.
2. **Saving never blocks and never reorders.**
   - A change is applied and published at once.
   - The newest value is queued for a single writer task, which drains whatever is newest until
     nothing is pending. Eleven rapid changes become one write of the last value.
   - Nothing is written until saved data has been read, so history that was never loaded cannot
     be overwritten.
3. **Restore on cold start.**
   - `AppCommand::RestoreSettings` runs on a worker at launch, before the startup self-check.
   - A choice the user makes before it finishes wins, and is then saved.
   - The UI shows the defaults until then. The jump to the saved appearance is instant (no
     theme animation at start-up); later changes animate as before.
4. **Failure is visible, never fatal.**
   - If storage cannot be read or written, `SettingsStatus::NotSaved(reason)` appears on the
     Themes screen ("Not saved: …. Choices apply until you close the app"), and a warning is
     logged once.
   - The app keeps working with the choices made in this session.
5. **Incident history** (`diagnostics` / `incidents.v1`).
   - Every failed check of a run becomes an incident.
   - A failure identical to that check's latest incident increases its count and last-seen
     time instead of adding a line.
   - At most 50 incidents are kept (the oldest go first). The format is one escaped,
     tab-separated line per incident; damaged lines are skipped.
   - Diagnostics shows **Current health** (only the latest self-check) and **Incident
     history** (newest first, with counts) in separate cards.
6. **Health report, sanitised twice.**
   - `HealthReport` is built in the application layer from the snapshot, plus warnings and
     errors from the log ring (already redacted, at most 50).
   - Every string is passed through `pd_core::redact` again.
   - It contains no database content and no setting other than the appearance name.
   - Text (`to_text`) and JSON (`to_json`, `format: 1`, written without a JSON library and
     checked by `serde_json` in tests) are produced by pure functions.
7. **Two small ports, one adapter each.**

   | Port | Desktop and mobile | Web |
   |---|---|---|
   | `Clipboard` | the window's hidden `TextInput` (`select-all()` + `copy()`: Slint's own clipboard) | `navigator.clipboard.writeText` (Slint's web backend has no clipboard) |
   | `ReportExporter` | `FolderExporter`: Downloads if it exists, else `<data>/reports`. Files are written to a temporary name, synced, then renamed; a name containing a path is refused | `DownloadExporter`: Blob URL downloads |

   `Clipboard::copy_text` is asynchronous and returns the platform's refusal, so the app
   reports "Copy failed: the browser refused …" rather than claiming a copy that did not
   happen.

## Consequences

- `AppPorts` gained `store`, `clipboard`, `exporter` and `app` (version and platform).
  `pd_ui_slint::launch` now hands the composition root `UiPorts { sink, clipboard }`.
- On phones, Export writes to the app's private folder. "Copy report" is how a report leaves
  the device until a share sheet is added; Diagnostics shows the folder it wrote to.
- A change made in the last few milliseconds before the process is killed can be lost. Each
  save is atomic, so the previous value stays intact.
