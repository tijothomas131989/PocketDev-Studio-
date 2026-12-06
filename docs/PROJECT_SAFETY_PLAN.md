# Project safety plan: files, verification and the CI budget

Written 2026-12-06, after GitHub stopped starting Actions jobs ("recent account payments have
failed or your spending limit needs to be increased").

## 1. What happened

The repository is **private**, so every Actions minute counts against the account's monthly
allowance. Before this change, every push ran all 14 CI jobs, including four on macOS runners
(billed at 10×) and two on Windows runners (2×).

| | Measured |
|---|---|
| One push, warm cache (run 47643009945) | 48 raw minutes = **126 billed minutes** (macOS: 80 of them) |
| One push, cold cache | up to about 300 billed minutes |
| 1–6 December: 14 runs, 173 jobs | 679 raw minutes = **about 2,125 billed minutes** |

That is more than the GitHub Free allowance for private repositories (2,000 minutes a month at
the time of writing; check the current figure under Settings → Billing & plans). The allowance
resets at the start of each billing month.

**The code was never at risk.** Every commit is on GitHub. What stopped is *verification* on
Windows, macOS, iOS and Android.

## 2. Keeping the files safe

| # | Measure | Protects against | Status |
|---|---|---|---|
| F1 | Every change is committed and pushed straight away (the session's stop hook enforces it) | losing work in an ephemeral container | in place |
| F2 | **Milestone tags** `m0.1` … `m0.8`: annotated, never moved, each on the commit that recorded that milestone's result | accidental history rewrite; finding a known-good state | **needs you**: the cloud session may push branches but not tags (refused, HTTP 403); commands below |
| F3 | A **second copy outside GitHub**: a mirror clone on your own computer, refreshed weekly (commands below) | losing the GitHub account, the repository or access | **needs you** (about 2 minutes a week) |
| F4 | Optional third copy: a mirror on another host (GitLab, Codeberg or a private server), pushed with the same mirror command | GitHub-wide outage or account lock | optional, needs an account |
| F5 | Protect `main` from force-push and deletion (Settings → Rules, or Branches → Branch protection, where your plan offers it for private repos) | a bad `push --force` wiping history | **needs you** |
| F6 | No secrets in the repository: `.gitignore` excludes keystores (`*.jks`, `*.keystore`, `*.p12`, `*.mobileprovision`) and `.env`; signing keys go into GitHub secrets or your own machine | leaking signing keys or tokens | in place |
| F7 | Evidence lives in git (`docs/PROGRESS.md`, `docs/evidence/`), not only in CI artifacts, which expire after 90 days | losing proof of what was verified | in place |

**Mirror copy on your computer (F3).** One-time setup:

```sh
git clone --mirror https://github.com/tijothomas131989/PocketDev-Studio-.git pocketdev-backup.git
```

Weekly (or before anything risky):

```sh
cd pocketdev-backup.git && git remote update --prune
git bundle create ../pocketdev-$(date +%Y%m%d).bundle --all   # optional single-file snapshot
```

To restore from the mirror or a bundle:

```sh
git clone pocketdev-backup.git pocketdev-studio          # or: git clone pocketdev-YYYYMMDD.bundle pocketdev-studio
git -C pocketdev-studio push --mirror <new-remote-url>   # only if GitHub itself was lost
```

**Milestone tags (F2).** Run once in any clone of the repository (your mirror works too):

```sh
git fetch origin
git tag -a m0.1 a622329 -m "Milestone 0.1: workspace and governance"
git tag -a m0.2 25fa43d -m "Milestone 0.2: platform shells"
git tag -a m0.3 19b0111 -m "Milestone 0.3: executor and observability"
git tag -a m0.4 6e71a22 -m "Milestone 0.4: theme engine"
git tag -a m0.5 6005242 -m "Milestone 0.5: adaptive layout"
git tag -a m0.6 ed6e180 -m "Milestone 0.6: pd-crypto"
git tag -a m0.7 c65f3f7 -m "Milestone 0.7: vault and encrypted storage"
git tag -a m0.8 3f14515 -m "Milestone 0.8: settings, incident history, health reports"
git push origin --tags
```

Tags do not start CI (the full run is manual), so pushing them costs no minutes.

To go back to a milestone: `git checkout m0.7` (read-only), or
`git switch -c fix-from-m0.7 m0.7` to work from it.

## 3. Verification without burning minutes

| Tier | When | What runs | Cost |
|---|---|---|---|
| **0: local** | before every push (the opt-in pre-push hook, or by hand) | `cargo xtask ci`: fmt, clippy `-D warnings`, all tests, cargo-deny, layers and colours on Linux; plus wasm clippy and the desktop and web runtime checks done in the session | 0 minutes |
| **1: every push and PR** | automatic; docs-only and Markdown-only changes do not trigger it | Linux gate, supply chain, Android, armv7 and wasm cross-checks, web bundle | about 10–30 minutes at 1× |
| **2: full** | **by hand, once per milestone** (Actions → CI → Run workflow, or `gh workflow run CI`) | adds the Windows and macOS gates, Apple and Windows cross-checks, the iOS simulator run, the Android emulator run, and the theme and layout galleries | about 130–300 billed minutes |

Monthly estimate: 40 pushes × about 25 minutes, plus 2 full runs × about 300, is roughly
1,600 billed minutes: under 2,000, with room for re-runs.

Turn on the local gate once per clone:

```sh
git config core.hooksPath scripts/git-hooks     # skip once with: git push --no-verify
```

Rules that keep the record honest:
- A milestone counts as verified on a platform only after a **green Tier 2 run** of that
  commit. `docs/PROGRESS.md` records the run ID.
- If Tier 2 cannot run (budget or billing), the milestone is recorded as "built and verified
  locally; waiting on CI", never as passed.

## 4. Options that remove the limit (your decision)

| Option | Effect | Trade-off |
|---|---|---|
| a. Wait for the monthly reset | Tier 2 for 0.7 and 0.8 can run then | nothing verified on Apple and Windows until then |
| b. Make the repository **public** | GitHub-hosted runners are free for public repositories | everyone can read the code; pick a licence first (ADR 0002 already covers Slint's terms) |
| c. A **self-hosted runner** on your own Mac | macOS, iOS simulator, and later iPhone runs cost no minutes | the Mac must be on during runs; for a private repo only |
| d. Raise the spending limit or buy minutes | everything keeps running per push | ongoing cost (macOS is the expensive part) |

Recommendation: (a) now, plus (c) when the Mac work starts in spike S1, which needs a Mac with
Xcode anyway. Choose (b) only if you are happy for the code to be open.

## 5. Order of work

1. Done with this plan: the two-tier CI, path filters and the pre-push hook.
2. You: create the mirror clone (F3), push the milestone tags (F2) and protect `main` (F5).
3. When minutes are available: one Tier 2 run on the latest commit. This is the first iOS
   simulator run, and it closes the 0.7 and 0.8 CI items in `docs/PROGRESS.md`.
4. Stage 0 sign-off then waits only on the physical-device checks.
