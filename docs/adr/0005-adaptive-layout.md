# ADR 0005: Adaptive layout (size classes, one navigation model, text scale)

- Status: Accepted (milestone 0.5)
- Context: Constitution §5 (adaptive multi-form-factor UI, universal centre alignment) and
  law 6 (no persistent transient overlays), roadmap Stage 0 item 2, FOUNDATION_PLAN §2.4.

## Decision

1. **Size classes from logical width.** `pd_core::WindowSizeClass` holds the rule: Compact
   below 600, Medium below 840, Expanded below 1200, Large below 1600, otherwise Extra large.
   The Slint window classifies its own width in a binding (`AppWindow.size-class`), so the
   layout reacts in the same frame, and copies the class into the `PdLayout` global for the
   screens. A test sweeps both sides of every breakpoint and asserts the Slint and Rust
   classifications agree.
2. **One navigation model, three chromes.** The current route is a single value owned by Rust
   (`AppSnapshot.route`, changed only by `AppCommand::Navigate`). Compact shows
   `PocketDevBottomNavigation`, Medium shows `PocketDevNavigationRail`, and Expanded and wider
   show `PocketDevNavigationDrawer`, which the top bar can collapse to an icon column. All
   three are built from one `NavItem`, show the same destinations and mark the same route.
3. **Chrome changes; content does not.** The chrome is created with `if` per size class, but the
   content area is the same element at every size, and the multi-pane workspace *positions*
   its panes (1 stacked, 2 side by side on Expanded and Large, 3 on Extra large) rather than
   creating them per class. Resizing or rotating keeps element state; UI-local state lives on
   the window (tap counter, draft text, drawer collapse) or in Rust (route, appearance).
4. **Single Page Title Rule.** `PocketDevTopBar` owns the page title, centred whether or not
   its leading (drawer toggle) and trailing (quick actions) buttons are shown. Screens never
   repeat it. Long titles wrap to two lines, then elide.
5. **Start-aligned exceptions are types.** `CodeSurface` and `TerminalSurface` are start-aligned
   by construction; screens never override alignment. Tabular rows (self-check, capabilities)
   align to columns, and drawer rows align to their icon column. Everything else is centred.
6. **Overlay reset rule.** Quick actions (a bottom sheet) is the first transient overlay. Its
   open flag is a private Slint property: never sent to Rust, never stored. The window closes it
   on every size class change and on navigation; the scrim and Escape close it too.
7. **Text scale from the platform.** Slint 1.19 already reports the platform's default font size
   (Android `fontScale`, iOS Dynamic Type, the Windows message font, the Linux desktop setting),
   so no platform FFI was needed. The window copies `1rem` into `PdType.platform-body`; body
   text is that value clamped to 14–28 px (100–200 % of the design size; platforms that report
   nothing get 14 px). Headings grow by the same pixels as body text rather than the same ratio,
   like Android 14's non-linear scaling, so 200 % text keeps a readable hierarchy (body 28,
   section 30, heading 32, title 34). Every `Text` takes its size from `PdType`.
8. **Measured label fallback.** The bottom bar measures its widest label with the current font;
   if it does not fit a slot, every slot becomes icon-only together (siblings keep one
   geometry), and labels elide as a last resort. Accessible labels are kept.
9. **Keyboard and D-pad.** Arrow keys on a focused navigation item move to the previous or next
   destination (wrapping); Enter or Space opens the focused item. This is the TV traversal model
   for the chrome; focus traversal inside screens arrives with each screen.

## Why

- A Rust-owned route makes "rotate the phone" a pure presentation change: the chrome is
  swapped and the route, appearance and work in progress are untouched.
- Positioning panes instead of re-creating them is what later keeps editor cursors, scroll
  positions and PTY views alive across fold/unfold and window resizes.
- Fixed pixel font sizes ignored the user's accessibility setting on every platform.

## Consequences

- The 0.4 CI failure was this class of bug: on the Ubuntu runner (DejaVu Sans, wider than the
  Inter font used locally) a row that cannot wrap made the page wider than a 320 px window. The
  adaptive test now checks every drawn element on every screen at 320 px for 100 %, 143 %,
  200 % and 300 % (clamped) text, and it passes locally under both Inter and DejaVu Sans
  (`FONTCONFIG_FILE` pointing at a config that prefers DejaVu reproduces the runner).
- Rows of controls that cannot wrap (status pills) must reflow at large text sizes; Slint 1.19
  has no wrapping flow layout.
- Rotation on a physical device and real OS text-size changes still need a device check: the
  headless test drives the same code path through `Window.default-font-size`.
