# ADR 0010: The terminal model

- Status: Accepted (Stage 1.1)
- Context: `FOUNDATION_PLAN` §1.2 #12 offers `alacritty_terminal`, or `vte` plus our own grid.
  §2.2 puts `pd-terminal` (parser and grid, pure) in the domain layer. ADR 0009 chose
  renderer C (one raster image per row). The terminal must also run in the web client.

## Decision

1. **Our own screen on top of `vte`**, in a new domain crate, `crates/domain/pd-terminal`.
   - `alacritty_terminal` 0.26 does not build for `wasm32-unknown-unknown`: its event loop pulls
     in `polling` ("polling does not support this target OS"). The web client needs the same
     model, so it is ruled out.
   - `vte` (the parser alacritty itself uses) and `unicode-width` are pure state machines and
     tables with no I/O. Both are added to the domain allow list in `cargo xtask check-layers`.
2. **The model stores colours as asked (`Default`, `Indexed`, `Rgb`).** A theme's `Palette` turns
   them into RGB when drawing, so a theme change never rewrites the screen.
3. **Damage is part of the model.** `take_damage()` returns `full`, `scrolled` (move all rows up)
   and the changed viewport rows. This is what renderer C needs to redraw only changed rows.
4. **Bounded memory** (`FOUNDATION_PLAN` §2.1 #4):
   - the scrollback is a ring (10,000 lines by default);
   - sizes are clamped to 1000 × 500;
   - replies are capped at 4 KiB and titles at 256 characters.
5. **Selection uses absolute line numbers.** The selection stays on its text while output
   scrolls, and is dropped when that text changes.
6. **Input encoding is in the model** (`pd_terminal::input`): keys, paste, mouse and focus
   reports follow xterm, and the UI never builds escape sequences.
   - Paste removes control characters, so pasted text cannot end bracketed paste early or
     inject commands.
7. **Programs may not reach the clipboard or read terminal state back.** OSC 52 (clipboard)
   and window or title reports are ignored, because a program could use them to read data or
   inject input. Only cursor position (DSR 6), status (DSR 5) and device attributes (DA) are
   answered.

## Verification

- Unit and behaviour tests (`src/tests.rs`). They include a randomised stream of 60,000 pieces
  with resizes, scrolling and selection that checks the invariants: the cursor stays on
  screen, and no wide character loses its spacer.
- **Differential test against tmux** (`scripts/conformance.sh`, run in CI on Linux):
  - real programs run in a tmux pane: `ls --color`, `less`, `vim` (edit, split, quit), `top`,
    scroll regions and wide characters;
  - their raw output is recorded and replayed through `pd-terminal`;
  - the final screen text and the cursor must equal tmux's.

## Consequences

- The model is ours to maintain. The supported sequence set is listed in `terminal.rs`. Gaps
  are known and kept small:
  - combining marks are dropped (the base character stays);
  - rows are not re-wrapped on resize;
  - DCS strings (Sixel, DECRQSS) are ignored.
- If a later stage needs a native-only feature from alacritty, the model can be swapped behind
  the same `Screen` reading API; renderers only use `visible_row`, `cursor_view`,
  `selected_span` and `take_damage`.
