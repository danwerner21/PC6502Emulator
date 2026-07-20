# Post-Rollback State of the Code — PC6502Emulator

**Investigation date:** 2026-07-20 (approx. 00:35–01:10 UTC)
**Scope:** Establish what the human's 2026-07-19 rollback actually did and whether the emulator is functional right now, from the repo itself — not from old bead close-reasons.
**Bead:** pe-tsaf
**Verification standard:** every claim below is backed by a command actually run during this investigation (transcripts kept in the investigating session); nothing is inherited from a prior bead's close-reason without being re-checked.

## 0. Bottom line (read this first)

**Is it functional right now?** Mostly yes, with one real caveat. The tree builds clean, all 44 automated tests pass, and both ROM-bank boot paths behave exactly as the last-documented "expected" baseline says they should (no crash, no hang, no new breakage). **But the specific bug this whole saga started with — the missing-`SETPAGE` spurious-BRK bug in `bios_video.asm`'s `WRVID`/`SCROLLUP` — is back.** Its fix was never pushed to GitHub before the rollback, so it silently reverted along with the unauthorized work the rollback was meant to remove. Nothing in the current boot check or test suite would catch this (see §6) — it's confirmed by direct source and binary-provenance inspection, not by observing a crash.

**What got lost in the rollback?** The rollback was a **full re-clone from GitHub** (`origin/main`, tip `d990d84`), not a `git reset` inside the old working copy (§2). Everything committed locally after `d990d84` and never pushed is gone from this repo's reach: the re-authorized SETPAGE fix (`ad1c2fc`), its regression test (`1434f59`), and the pe-ict0 QUICKSTART correction (`d90562b`). The original *unauthorized* fix (`3079c70`) and its revert (`8754f04`) are gone too, but since those were slated to be undone anyway, that specific loss is neutral. Net effect: the tree isn't just missing the unapproved work, it's missing the legitimate follow-up work that was authorized and redone on top of it.

**Is any uncommitted work at risk right now?** No. `git status` is clean. The one thing worth flagging: the just-completed pe-t6fr video work (`c3aad03`) is committed locally but **not yet pushed to `origin/main`** — i.e., it currently sits in exactly the same "local-only" state that caused the SETPAGE fix to be lost. It isn't at risk of being silently discarded the way the SETPAGE fix was (nothing is proposing to re-clone again), but if a similar rollback-by-reclone ever happens before it's pushed, it would vanish the same way. Pushing it is a one-command decision for the human; not done here since this bead is investigation-only.

**Is the pe-ict0 (a)/(b) decision still the open question?** Yes, but it's no longer first in line. pe-ict0 left two unimplemented options for the CONSOLE=19/ACIA-routing gap ([a] firmware/OS dual-console change requiring sign-off, or [b] emulator-only stderr hint, no sign-off needed) — that choice is still exactly as open as pe-ict0 left it; nothing here changes it. But re-applying the already-authorized SETPAGE fix is a more basic prerequisite that now sits ahead of it, since it was previously fixed and working and has since regressed.

---

## 1. Git ground truth

Current HEAD:
```
commit c3aad0309d66230eccb0587f3b889b4493b3357c
Author: Dan Werner <danwerner21@gmail.com>
Date:   Sun Jul 19 22:22:02 2026 +0000
    feat(pe-t6fr): re-enable emulator video output, scoped to Wyrmhold
```
This is pe-t6fr's video-card work (VideoCard model, video_server.rs, `--video` flag, gate tests m7/m8/wyrmhold_video_gate), scoped entirely to `emulator/` per that bead's rule.

`git status --porcelain`: **empty**. Working tree clean, nothing uncommitted.

`git log --oneline -3`:
```
c3aad03 feat(pe-t6fr): re-enable emulator video output, scoped to Wyrmhold
d990d84 docs: investigate memory-mapped video card emulation requirements (mc-ehx)
bf58ed6 fix(pe-1rx): resolve m3 gate's rom.hex path via ancestor walk, not fixed depth
```

`origin` is `https://github.com/danwerner21/PC6502Emulator.git`; `origin/main` tip (after `git fetch --all`) is **`d990d84`** — identical to the second commit above. HEAD is exactly one commit ahead of `origin/main` (the unpushed pe-t6fr commit).

## 2. What actually happened: a full re-clone, not a `git reset`

`git reflog show --all` for this repository contains exactly two events, total:
```
d990d84 refs/heads/main@{1}: clone: from https://github.com/danwerner21/PC6502Emulator.git   (2026-07-19 19:47:35 +0000)
c3aad03 refs/heads/main@{0}: commit: feat(pe-t6fr): re-enable emulator video output, ...        (2026-07-19 22:22:02 +0000)
```
There is no reset, checkout, or rebase event anywhere in the reflog — the local repository's history begins at a **clone**, landing exactly at `origin/main`'s current tip. This is not a partial/shallow clone (`.git/shallow` doesn't exist; `git branch -a` shows a normal full `main` + `origin/main`).

The bead's background section names three commits as "the last bead-documented good state": `d90562b` (pe-ict0 docs fix), on top of `1434f59` (new gate test) and `ad1c2fc` (SETPAGE reapplied). **None of the three exist anywhere reachable from this repository:**
```
$ git cat-file -t d90562b   → fatal: Not a valid object name
$ git cat-file -t 1434f59   → fatal: Not a valid object name
$ git cat-file -t ad1c2fc   → fatal: Not a valid object name
$ git log --all --oneline | grep -iE 'd90562b|1434f59|ad1c2fc'   → (no output)
$ git fsck --unreachable --dangling   → (no output — object store is clean, nothing dangling either)
```
They aren't just unreachable-but-present (which `fsck --dangling` would show); they are **absent from the object database entirely**. Combined with `origin/main` topping out at `d990d84` (one commit *before* `ad1c2fc` in the bead's own ordering), the conclusion is direct: `ad1c2fc`, `1434f59`, and `d90562b` were committed in some local working copy that existed before 2026-07-19 19:47:35 UTC, were **never pushed to GitHub**, and were permanently cut off from this repo the moment that copy was replaced with a fresh clone. The same is true of the earlier unauthorized fix `3079c70` and its revert `8754f04` — also absent, also never pushed — but their loss doesn't matter functionally since they were meant to cancel out anyway.

Practical framing for whoever picks this up next: "rolled back" here means *replaced the working copy with what GitHub already had*, not *undid specific commits*. Anything living only in the discarded copy and not yet pushed is gone, full stop — there's no local reflog, stash, or dangling object left to recover it from, at least not from this vantage point. (This investigation only had access to this one clone; it can't rule out that another machine/clone with those commits still exists somewhere.)

There is also a `worktrees/` directory at the rig root (`pe-736`, `pe-afx`, `pe-cs9`, `pe-czj`, `pe-fp3`, `pe-lbw`, `pe-ztw`) — these are **not** real git worktrees (`git worktree list` shows only the main checkout); they're empty (0-byte) directories, all timestamped to the same clone operation except one touched later. Noted for completeness; they hold nothing relevant to this investigation.

## 3. Scope-violation check

Searched the full history (42 commits) for anything touching `PC6502_firmware_source/`, `DOS65_OS/`, or any `disk.img`, with any kind of change (add/modify/delete):

```
$ git log --name-status --oneline -- PC6502_firmware_source/ DOS65_OS/ '*disk.img'
af59453 -more work
A       emulator/disk_image/disk.img
d65a027 work
A       DOS65_OS/... (initial import, ~90 files)
```
Only **two** commits ever touch these paths, and both are **pure additions** from the repository's initial bootstrap (`d65a027`/`af59453` — before this rig adopted its `type(bead-id): summary` commit convention, hence the generic messages). No modification or deletion of anything under these paths appears anywhere in the 42-commit history; `git log --name-status ... | grep -E '^[MDR]'` over the same pathspecs returns nothing.

**Conclusion: no scope violation is visible in the current git history.** This doesn't contradict the human's report of "unapproved work" — it confirms it happened the way §2 describes: the unapproved commit (`3079c70`, touching `bios_video.asm`) and everything after it lived only in the pre-rollback local copy and was never pushed, so it was never something `git log` on *this* clone could ever have shown in the first place. There's nothing further to clean up here; the re-clone already did that, as a side effect.

## 4. Functional check: `cargo test --release`

Run fresh at current HEAD (`c3aad03`), full output captured, not summarized from a prior claim:

```
running 4 tests    (config_load.rs)              — 4 passed
running 1 test     (m1_serial_gate.rs)            — 1 passed
running 7 tests    (m2_mmu_gate.rs)                — 7 passed
running 2 tests    (m3_xt_ide_gate.rs)              — 2 passed
running 2 tests    (m4_dos_boot_gate.rs)             — 2 passed
running 4 tests    (m5_disk_io_gate.rs)               — 4 passed
running 10 tests   (m6_rtc_config_gate.rs)             — 10 passed
running 6 tests    (m7_video_core_gate.rs)               — 6 passed
running 7 tests    (m8_video_frontend_gate.rs)             — 7 passed
running 1 test     (wyrmhold_video_gate.rs)                — 1 passed
+ 2 empty unittest binaries (lib.rs/main.rs) + doc-tests, 0 tests each
```
**Total: 44 passed, 0 failed, 0 ignored.** This matches pe-t6fr's own close-reason claim ("44 tests, all green") — independently re-run and re-counted here, not taken on trust. Build itself: `Finished release profile [optimized] target(s)` with no errors (compile was a no-op/cached — binaries were already built from the pe-t6fr session — but the full test binaries executed and reported fresh results just now).

Notable **absence**: there is no regression test anywhere in this suite for the SETPAGE/spurious-BRK bug (§6) — that test was `1434f59`, one of the three commits lost in §2. A fully-green suite right now does not mean that bug is fixed; it means the test that would have caught it doesn't exist in this tree.

## 5. Boot check

Ran the bead's documented repro verbatim:
```
cd emulator && cargo run --release -- --config config/default.toml
```
`config/default.toml`'s current `rom_bank` value is **`"base"`**, not `"video"`. This differs from what pe-70vl/pe-x2fj/pe-ig4l exercised (their captured output shows `bank: video`) — worth knowing before comparing behavior 1:1 against those beads' findings. Ran both banks for a complete picture:

**(a) As committed (`rom_bank = "base"`):** Process starts, prints the config lines + ASCII banner, then immediately prints a Supermon register dump (`PC SR AC XR YR SP V1.2 / ; F042 37 00 10 00 FF`) and sits there. Checked via `ps` at +35s and +67s: `STAT=R` (running, not blocked), `%CPU` climbing steadily (82%→87%), output byte-for-byte unchanged the whole time. **This is expected, by-design behavior, not a bug or a hang** — confirmed by reading `PC6502_firmware_source/6502PCbios.asm`: `COLD_START` ends with `.IFDEF VIDEO / JMP BOOT / .ENDIF` followed by a bare `BRK ; PERFORM BRK (START MONITOR)`. For a base-bank build (no `VIDEO` define), cold boot is *designed* to self-BRK straight into the Supermon monitor, and the register dump is exactly what `BRKROUTINE`/`DSPLYR` is supposed to print as the monitor's own prompt. The busy `STAT=R` loop is Supermon idling at its command prompt, polling for serial input. No crash.

**(b) With `rom_bank = "video"`** (matching what pe-70vl/pe-ig4l/pe-x2fj actually tested — reproduced via a temporary local config, not committed anywhere): banner prints, then **silence** — no register dump, no further output — for the full 43s the process was watched. `ps` showed the same alive/spinning signature (`STAT=R`, `%CPU` 92.6%, no exit). This matches pe-70vl's own documented "expected" baseline exactly (frozen at the banner, alive, no crash) and is consistent with pe-ict0's finding that `CONSOLE=19` (forced under `VIDEO` builds) never routes DOS/65's own console output to the ACIA — silence here is the known, already-explained gap, not new breakage. Did not test the `--video`/HTTP `/frame` path (pe-t6fr's own separate, already-closed deliverable); out of scope for this repro.

**Neither run crashed, panicked, or exited unexpectedly.** Both match their respective documented-expected behavior. Critically, **neither run is capable of revealing the SETPAGE regression** either way: (a) never reaches `bios_video.asm`'s code at all (no `VIDEO` define, no `BOOT`/DOS65 path), and (b) reaches it but its output is invisible over serial regardless of whether the bug is present, per the same CONSOLE=19 gap. See §6 for how that regression was actually confirmed.

## 6. The SETPAGE regression is back — confirmed by source and by binary provenance

Two independent checks agree:

**Source:** `PC6502_firmware_source/bios_video.asm` — neither `WRVID` (line 238) nor `SCROLLUP` (line 442) contains a call to `SETPAGE` (`JSR $FFF6`) anywhere in their bodies (checked by locating both label bodies and grepping for `SETPAGE` within their span). This is exactly the bug pe-f70p originally found and pe-ig4l's `ad1c2fc` fixed — and `ad1c2fc` is one of the three commits confirmed gone in §2.

**Binary provenance:** the routines in question aren't part of the ROM image at all — `dos65drv.asm:137` (`.INCLUDE "bios_video.asm"`) shows they compile into the **DOS/65 disk driver**, not `6502PCbios.asm`/`rom.hex`. The disk driver ships as part of `emulator/disk_image/disk.img`. Per §3, `disk.img` has been touched by exactly **one** commit in this repository's entire history (`af59453`, a pure add, part of the initial bootstrap) and has never been rebuilt or modified since. So the `disk.img` currently in the tree was never rebuilt with the SETPAGE fix in the first place, in any commit this repo has ever had — source and shipped binary are consistent with each other, and both say the fix is absent.

Net effect: this specific bug — a spurious BRK triggered from `WRVID`/`SCROLLUP` — is live in the current tree again, right now. It just doesn't show up in §4's test suite (the regression test for it was lost with `1434f59`) or in §5's boot checks (the affected code path's own output is invisible over serial under the current config either way, independent of whether the bug fires).

## 7. Summary for whoever picks this up next

- Re-applying `ad1c2fc`'s SETPAGE fix (and ideally `1434f59`'s regression test, so this doesn't happen a third time silently) is the most direct next step, and it's a *repeat* of already-authorized, already-done work — not a new decision. Needs the same sign-off process pe-ig4l went through, per this rig's standing rule that `PC6502_firmware_source/`/`DOS65_OS/`/`disk.img` changes always require explicit human authorization first (this bead did **not** touch any of those paths, per its own scope restriction).
- The pe-ict0 (a)/(b) console-routing decision is unaffected and still open, independently of the above.
- Recommend pushing `c3aad03` (and whatever lands from re-applying the SETPAGE fix) to `origin/main` promptly — the exact failure mode in this report (good work existing only in a local clone) is what created the need for this report in the first place.
