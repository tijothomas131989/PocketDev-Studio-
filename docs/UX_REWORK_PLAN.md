# UX rework plan: first run, managers and the Terminal

Written 2026-12-07, after testing APK `apk-5-0b85ee3` on a phone. The reference design is
`terminal.html`, a mock-up the user supplied in the session (not in the repository).

## 1. What the user asked for, and where the app stands

| # | Ask | Today | Why it looks missing |
|---|---|---|---|
| A | Terminal like the mock-up: tabs that can each be closed; Start/Pause, Stop, Clear, Copy all, Import script, Inspector, History, Settings | The Code page has a demo code card, a terminal card with `sh 1` tabs and "+", and a "This window" card | The terminal is a small demo pane, not a screen. Copy, paste, new tab and close tab exist only as desktop shortcuts. There is no Pause, Stop, History, Inspector, Import, settings or extra-keys row. |
| B | Runtime Manager page | Exists as the **Toolchains** card | It is the third card down Health → Overview, under the health checks and the incident list. |
| C | Environment Manager page, with Ubuntu arm64 and Linux foundation downloads | Exists as the **Environments** card: Install Ubuntu, a progress line, Set up developer tools, Make default | Same: it is the fourth card in Health → Overview. Nothing on Home points to it. |
| D | Ask for permissions on first run, each with a button that opens the right system screen | Not done. The manifest asks only for `INTERNET`, and there is no Java/Kotlin code. | — |
| E | Guided set-up after permissions: Ubuntu, then the Linux foundation, each step download → verify → install → verify → configure → verify, fixing failures itself; progress with MB | Partly: the installer downloads with a byte count, checks SHA-256, unpacks and rolls back on failure, and **Set up** runs `apt`. But Ubuntu and the foundation are two separate buttons, there is no step list, no MB progress for `apt`, no Java, no environment variables and no automatic recovery. | — |
| F | Show Home only after set-up has finished | Not done | — |

Two bugs seen in the phone screenshot:
- A stray `e` at the right of the terminal's prompt line, which needs a look at the raster's last column.
- Nothing visible draws under the status bar. The safe-area fix in `0b85ee3` should cover the top; confirm on the device.

## 2. Decisions (confirmed by the user, 2026-12-07)

1. **Terminals work for every environment.** A terminal runs in any environment the app knows: the device's own shell, Ubuntu, and whatever is installed later (other distributions, language runtimes inside them). The New terminal sheet lists environments from the registry, not a fixed list, so a new environment appears there by itself. Every toolbar action (start, pause, stop, clear, copy, import, inspect, history) works the same in each. The mock-up's Windows, macOS, WSL and Docker tiles are not shown on a phone, because nothing there can run them.
2. **Navigation follows the mock-up:** Home · Projects · Chat · **Add** (the raised round button) · Terminal · Notes · Settings.
   - **Settings** is the hub for Environments, Runtimes, Health, Themes and About, each a full page.
   - **Add** opens a sheet: New terminal, Install an environment, Install a runtime, Import a script.
   - **Projects, Chat and Notes** show what each will do and which stage brings it, until those stages are built.
   - The wide-screen drawer lists the same pages.
3. **Look: the app's own themes.** The mock-up's shapes (raised tiles with a lip, tab cards, sheets, toggles, sliders, progress bars, toasts) become components drawn from the current theme's tokens. They follow whichever of the 20 appearances is chosen. No theme is added or made default.
4. **The foundation is for building in every major language.** Set-up installs, as separate items each verified on its own:
   - Core tools: ca-certificates, curl, wget, git, unzip/zip, xz, less, nano;
   - C/C++: build-essential, cmake, pkg-config, gdb;
   - Python 3 with pip and venv;
   - Java: OpenJDK 21 (headless), with `JAVA_HOME` set;
   - Node.js with npm.

   The **Runtimes** page installs more on demand: Go, Rust (`rustup`), Kotlin, Gradle, Maven, Ruby, PHP, .NET, and so on, each through the same download → verify → install → verify → configure → verify steps.
5. **No dead end.** Home stays hidden until set-up finishes. If a step still fails after its automatic fixes, the card shows **Retry**, **Copy log** and a small **Set up later** link, so a phone that is offline is not locked out. Set-up then waits on Home as a banner.
6. **Ready for Google Play.** Long installs keep running without anyone watching, by means Play's policies allow:
   - **During set-up and installs:** a foreground service of type `dataSync` with a progress notification. On Android 14 and later, large downloads also run as **user-initiated data transfer jobs**, which Android lets run in the background and which survive the app being swiped away.
   - **While terminals are running:** a foreground service of type `specialUse`, declared with its reason, as Play requires.
   - **Battery:** the Permissions card offers "Unrestricted battery" through the direct system dialog. Play allows this permission for apps whose core function needs it (long builds), and the reason is written in the Play declaration. The app works without it.
   - **Notifications:** asked for in the app (Android 13+), because the foreground service needs them to show progress.

## 3. The work, in stages

Each stage keeps the usual rules: build, clippy, tests, a desktop run on Xvfb with screenshots, the emulator job in CI, a commit, a full CI run, a `PROGRESS.md` entry and an APK for the phone.

### U1: Navigation as in the mock-up, and the managers as pages

- **Routing.**
  - The routes become Home, Projects, Chat, Terminal, Notes and Settings, plus the Settings pages Environments, Runtimes, Health, Themes and About.
  - The bottom bar has a raised **Add** button in the middle, which opens the Add sheet.
  - A Settings page shows a back arrow in the top bar.
  - Routes saved by older versions (`Code`, `Health`, `Themes`, `About`) map to the new ones.
- **Pages.**
  - The Environments and Toolchains cards move out of Health into their own pages, Environments and Runtimes.
  - Health keeps the self-check, incidents, sessions, logs and report.
  - The current Code page's terminal becomes the Terminal page; U4 redesigns it.
- **Home.** A status card says what is installed, what is set up and which environment is the default, with buttons to Environments and Runtimes.
- **Fix:** the stray `e`.
- **Tests:** the layout tests cover the new destinations. Screenshots at 400 px and 1280 px.

### U2: First-run permissions (Android)

- **Domain / ports.**
  - `pd-ports` gains a `DevicePermissions` port: `list() -> Vec<PermissionState>` and `request(kind)`.
  - `PermissionKind` is one of Notifications, Background (foreground service), Battery (ignore battery optimisation) and Keep awake.
  - Each state is Granted, Denied, NotNeeded (an older Android, or the desktop) or Unknown.
- **Android platform.**
  - A small Java class `PocketDevBridge` in `platforms/android`, built by Gradle, which already packages the APK. Rust calls it over JNI through the `AndroidApp` VM handle.
  - Notifications (Android 13+): `requestPermissions(POST_NOTIFICATIONS)`, the system dialog in the app.
  - Battery: `ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS` with the app's package, the system's one-tap "Allow" dialog. This needs `REQUEST_IGNORE_BATTERY_OPTIMIZATIONS`. Google Play allows it only for some kinds of app, so a Play build would open the battery settings list instead.
  - Background: a foreground service, `PocketDevService`, of type `specialUse` (terminals) and `dataSync` (downloads), with a "PocketDev is running" notification. It starts while an install or a terminal is running, so Android does not stop them when the app is in the background.
  - Many processes (Android 12+): the system may kill an app's extra processes. No permission lifts this. The card explains it and has a button that opens Developer options, where Android 14+ has "Disable child process restrictions".
  - The state is read again each time the app comes back to the front (`onResume`), so the card updates after each dialog without a restart.
- **Desktop / iOS:** everything is NotNeeded, and the step is skipped.
- **Application.** An `OnboardingController` stores the stage (Permissions → Set-up → Done) in encrypted settings.
- **UI.** The Welcome / Permissions card has one row per permission: an icon, what it is for, its state, and an **Allow** button that opens the dialog. **Continue** is always enabled, and lists what is still off.
- **CI:** the emulator job grants with `adb shell pm grant` and `dumpsys deviceidle whitelist +…`, then checks that the app reads Granted.

### U3: One guided set-up: Ubuntu, then the Linux foundation

- **Domain.** A `SetupPlan` is an ordered list of items: Ubuntu 24.04 arm64, Core tools, C/C++, Python, Java. Each item has steps, and each step is one of:
  - **Download**: bytes received and total, shown as MB.
  - **Verify download**: SHA-256 for the Ubuntu archive. For packages, `apt` checks the signed archive.
  - **Install**: unpack, or `apt-get install`.
  - **Verify install**: real checks, such as `/etc/os-release` naming Ubuntu 24.04 on aarch64, `gcc --version`, `python3 --version`, `java -version`.
  - **Configure**: write `resolv.conf`, `hosts`, the locale, `HOME`, the user and `PATH`. Each item's environment, such as `JAVA_HOME`, goes into `/etc/profile.d/pocketdev.sh`.
  - **Verify configure**: a fresh login shell sees the variables, and DNS resolves.
- **Everything installs into one file system:** the single Ubuntu root in the app's data folder, which the registry records.
- **Engine (application).**
  - A `SetupPipeline` runs the plan one step at a time. Each step's result is saved, so a restart resumes at the failed or unfinished step.
  - Downloads use the existing resumable installer. `apt` runs with `-o APT::Status-Fd`, so its download and install progress becomes MB and percentages.
- **Automatic fixes.** A table of known failures, each with a fix tried at most twice, then Retry / Copy log:

  | Failure seen | Fix tried |
  |---|---|
  | DNS fails in the guest | Rewrite `resolv.conf` with the device's DNS, then public resolvers |
  | Download cut off | Resume from the last byte |
  | SHA-256 mismatch | Delete and download again once |
  | `dpkg was interrupted` | `dpkg --configure -a` |
  | Broken dependencies | `apt-get -f install` |
  | 404 from the mirror | `apt-get update`, then retry |
  | `apt` lock held | Wait, then retry |
  | Disk full | Stop and say how much space is needed |
  | Network off | Wait for the network, then go on |

  Every attempt and its output goes to the log, under the Installer area.
- **UI.** A Set-up card with:
  - an overall progress bar ("Step 7 of 23 · 84.2 of 212 MB");
  - the item list, where each item shows ✓, a spinner or ✗, opens to its steps, and shows a live MB bar while downloading or installing;
  - Cancel, and Retry on failure.
  - When it finishes, Ubuntu becomes the default environment and the app opens Home.
- **Tests:**
  - unit tests for the plan, resuming and each recovery rule, using a fake `ExecutionEnvironment` that fails on cue;
  - a desktop run with proot;
  - the full chain on the emulator in CI.

### U4: The Terminal screen

The screen follows the mock-up from top to bottom.

- **App bar:** logo, "PocketDev Studio / Terminal", **Search** (find in the output, with matches highlighted) and **Expand** (full screen: only the tabs, the terminal and the keys).
- **Tab strip:**
  - Each tab shows its environment's icon, a dot for its state (lime running, amber paused, grey stopped), its name and its shell.
  - Each tab has a **×**. Closing a tab whose program is still running asks first.
  - The **+** button opens the New terminal sheet.
  - Tabs scroll sideways, and can be renamed with a long press.
- **Toolbar,** in the mock-up's order:
  - **Pause / Resume**: `SIGSTOP` / `SIGCONT` to the program's process group. The button becomes **Start** for a stopped tab, which starts its shell again.
  - **Stop**: `SIGINT`, then `SIGTERM`, then `SIGKILL` to the group, reusing the Stage 3.3 stopping code. The tab stays open, marked Stopped.
  - **Add**, **Copy all** (all output to the clipboard, then a toast "Output copied · N lines"), **Import**, **Inspect**, **Settings**, **History**.
  - **Clear**: clears the screen and the scrollback.
- **Terminal card:**
  - a header with the run state and uptime, and "shell · arch · cols×rows";
  - the screen;
  - an **extra-keys row** (Esc, Tab, Ctrl, Alt and the arrows; Ctrl and Alt stay on for the next key);
  - a **command line** with Enter, for typing comfortably on a phone. Typing straight into the screen still works.
- **Inspector strip:** CPU, memory, PID and uptime, updated every second while the screen is visible.

**Layers:**
- **Domain:**
  - `pd-session`: `SessionState { Running, Paused, Stopped { exit } }`;
  - `pd-terminal`: export the scrollback as text, clear it, and search.
- **Ports:** `ProcessControl` (pause, resume, interrupt, terminate) and `ProcessStats` (CPU, memory, child processes) on sessions.
- **Infrastructure:** `pd-pty` sends signals to the process group, and reads stats from `/proc/<pid>` (Linux and Android), or `sysctl` / `proc_pidinfo` (macOS).
- **Application:** new `AppCommand`s per action, and the session list in the snapshot carries state and stats.
- **Presentation:** a `TerminalScreen` with presenters and tests.

### U5: The Terminal's sheets

- **New terminal:**
  - environment tiles (every environment in the registry: Device, Ubuntu, and anything installed later);
  - a name;
  - the start folder (`~` or the project);
  - **Create terminal**.
- **Import script:**
  - **Device**: Android's own file picker through the Java bridge (`ACTION_OPEN_DOCUMENT`), or a file dialog on the desktop;
  - **Paste**: text from the clipboard;
  - **GitHub**: a raw URL, with its host on the allow-list.
  - Scripts are kept in the app's `scripts/` folder and copied into the environment's `~/scripts`.
  - The list shows name, size and date, with **Run**.
  - Toggles: **Make executable** and **Run after import**.
  - `.sh`/`.bash` run with `bash`, `.py` with `python3`, `.zsh` with `zsh` if it is installed. `.ps1` and `.bat` are listed but can only run where PowerShell or cmd exists.
  - Test suites are run the same way (for example `run-tests.sh`), and the exit code shows on the tab.
- **Inspector:**
  - platform, shell, PID, uptime, size and encoding;
  - CPU and memory bars;
  - the process list with a **kill** button per process;
  - the working directory, and the environment variables (with secrets masked).
- **Settings,** which apply to all terminals and are kept in encrypted settings:
  - font size (slider);
  - terminal colours (Midnight, Matrix, Sunset, or Follow app theme);
  - cursor (block, bar or underline);
  - haptic key feedback;
  - keep the screen awake (`FLAG_KEEP_SCREEN_ON` through the bridge);
  - scroll to new output;
  - scrollback lines;
  - default environment and shell. This is the same setting as Make default.
  - "Wrap long lines" is left out: a terminal's programs decide wrapping. This can be revisited.
- **History:**
  - Commands are taken from the command line and from Enter on the screen (when the shell's echo is plain), and saved in the encrypted database.
  - There is a search box, and the list can show This terminal or All terminals.
  - Each row has **Copy** and **Run**, and **Clear history** empties the list.
  - Commands that look like they carry a secret (`password=`, `token`, `export *_KEY=`) are not saved.

## 4. Order and size

| Stage | Depends on | Size |
|---|---|---|
| U1 Managers visible + Home status | — | Small |
| U2 Permissions | U1 (Home gating) | Medium: first Java code, foreground service |
| U3 Guided set-up | U2 (background service keeps it alive) | Large |
| U4 Terminal screen | U1 (route) | Large |
| U5 Terminal sheets | U4 | Large |

U4 and U5 can be built while U3 is in CI, because they touch different crates.

## 5. Risks

- **Phone background limits** vary by manufacturer (Xiaomi, Samsung, Oppo). The foreground service and the battery exemption cover stock Android. The Permissions card links to the maker's own "autostart" page where one exists.
- **Download size:**
  - Ubuntu base: about 30 MB;
  - Core tools, C/C++ and Python: about 150 MB;
  - Java: another 100–200 MB.
  - The card states the total before starting, and checks free space first.
- **Pause under proot:** the signals go to the process group as seen by proot. This is checked on the emulator in U4.
- **Command history:** a full-screen program (an editor, `top`) is not a command line. History records only what comes from the command line, plus Enter on a plain prompt.
