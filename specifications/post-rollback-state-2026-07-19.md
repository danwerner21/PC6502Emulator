# Post-Rollback State of the Code — PC6502Emulator

**Investigation date:** 2026-07-20 (approx. 00:35–01:10 UTC)
**Scope:** Establish what the human's 2026-07-19 rollback actually did and whether the emulator is functional right now, from the repo itself — not from old bead close-reasons.
**Bead:** pe-tsaf
**Verification standard:** every claim below is backed by a command actually run during this investigation (transcripts kept in the investigating session); nothing is inherited from a prior bead's close-reason without being re-checked.

## 0. Bottom line (read this first)

**IMPORTANT CORRECTION (added after initial publication, same investigation pass):** the first version of this section characterized the absence of `bios_video.asm`'s `SETPAGE` calls as a regressed "bug" that should be fixed. That was wrong and is corrected below — see §6 for why. Firmware/`DOS65_OS`/wyrmhold/utility source is the project's hardware-verified reference oracle; per the human's explicit post-rollback ruling (quoted in `bd show pe-t6fr`'s ABSOLUTE SCOPE RULE, and independently recorded in this investigating session's own memory), it is never buggy and the earlier `SETPAGE` fix (`ad1c2fc`) was itself the mistake. It must not be reapplied. Apologies for the churn if anyone read the pre-correction version.

**Is it functional right now?** Yes, as far as this investigation could exercise it. The tree builds clean, all 44 automated tests pass, and both ROM-bank boot paths behave exactly as the last-documented "expected" baseline says they should (no crash, no hang, no new breakage). `bios_video.asm`'s `WRVID`/`SCROLLUP` currently contain no `SETPAGE` call (§6) — that matches the pre-`ad1c2fc` state, i.e. the hardware-verified baseline the rollback was meant to restore. This is not evidence of a functional problem; no crash or divergence was observed in this investigation's boot checks under either ROM bank.

**What got lost in the rollback?** The rollback was a **full re-clone from GitHub** (`origin/main`, tip `d990d84`), not a `git reset` inside the old working copy (§2). Everything committed locally after `d990d84` and never pushed is gone from this repo's reach: the `SETPAGE` fix (`ad1c2fc`), its regression test (`1434f59`), and the pe-ict0 QUICKSTART correction (`d90562b`), plus the original unauthorized fix (`3079c70`) and its revert (`8754f04`). Per §6, losing `ad1c2fc`/`1434f59` is consistent with, not contrary to, the human's stated intent for this rollback — it isn't something to reverse. The QUICKSTART correction (`d90562b`) is pure documentation with no firmware/scope implications; whether it's worth re-doing is a much smaller, low-stakes call left for the human, not re-done here.

**Is any uncommitted work at risk right now?** No. `git status` is clean. The one thing worth flagging: the just-completed pe-t6fr video work (`c3aad03`) is committed locally but **not yet pushed to `origin/main`**. That's a normal, low-urgency state (not a repeat of the `ad1c2fc` loss pattern — nothing is proposing another re-clone), but pushing it soon removes any doubt. Not done here since this bead is investigation-only.

**Is the pe-ict0 (a)/(b) decision still the open question?** Yes, unchanged. pe-ict0 left two unimplemented options for the `CONSOLE=19`/ACIA-routing gap ([a] firmware/OS dual-console change, or [b] emulator-only stderr hint) — per the ABSOLUTE SCOPE RULE now in force, option (a) is no longer available at all (any firmware/OS change is categorically out, sign-off or not), which narrows this to option (b) or "leave as documented, known, by-design behavior." That's a call for the human, not made here.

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

Notable **absence**: `1434f59` — the gate test written specifically to exercise `WRVID`/`SCROLLUP`'s `SETPAGE` behavior — is one of the three commits lost in §2, so it isn't part of this 44-test count. See §6: given the current, restored firmware state is the correct baseline (not a bug), that absence isn't a coverage gap that needs backfilling for that reason. It would only be worth re-adding if someone independently decides emulator-side `SETPAGE`/paging behavior needs its own regression test going forward.

## 5. Boot check

Ran the bead's documented repro verbatim:
```
cd emulator && cargo run --release -- --config config/default.toml
```
`config/default.toml`'s current `rom_bank` value is **`"base"`**, not `"video"`. This differs from what pe-70vl/pe-x2fj/pe-ig4l exercised (their captured output shows `bank: video`) — worth knowing before comparing behavior 1:1 against those beads' findings. Ran both banks for a complete picture:

**(a) As committed (`rom_bank = "base"`):** Process starts, prints the config lines + ASCII banner, then immediately prints a Supermon register dump (`PC SR AC XR YR SP V1.2 / ; F042 37 00 10 00 FF`) and sits there. Checked via `ps` at +35s and +67s: `STAT=R` (running, not blocked), `%CPU` climbing steadily (82%→87%), output byte-for-byte unchanged the whole time. **This is expected, by-design behavior, not a bug or a hang** — confirmed by reading `PC6502_firmware_source/6502PCbios.asm`: `COLD_START` ends with `.IFDEF VIDEO / JMP BOOT / .ENDIF` followed by a bare `BRK ; PERFORM BRK (START MONITOR)`. For a base-bank build (no `VIDEO` define), cold boot is *designed* to self-BRK straight into the Supermon monitor, and the register dump is exactly what `BRKROUTINE`/`DSPLYR` is supposed to print as the monitor's own prompt. The busy `STAT=R` loop is Supermon idling at its command prompt, polling for serial input. No crash.

**(b) With `rom_bank = "video"`** (matching what pe-70vl/pe-ig4l/pe-x2fj actually tested — reproduced via a temporary local config, not committed anywhere): banner prints, then **silence** — no register dump, no further output — for the full 43s the process was watched. `ps` showed the same alive/spinning signature (`STAT=R`, `%CPU` 92.6%, no exit). This matches pe-70vl's own documented "expected" baseline exactly (frozen at the banner, alive, no crash) and is consistent with pe-ict0's finding that `CONSOLE=19` (forced under `VIDEO` builds) never routes DOS/65's own console output to the ACIA — silence here is the known, already-explained gap, not new breakage. Did not test the `--video`/HTTP `/frame` path (pe-t6fr's own separate, already-closed deliverable); out of scope for this repro.

**Neither run crashed, panicked, or exited unexpectedly.** Both match their respective documented-expected behavior. Note for anyone comparing against `bios_video.asm`'s current (pre-`ad1c2fc`) source directly (§6): neither run actually exercises whether that matters — (a) never reaches `bios_video.asm`'s code at all (no `VIDEO` define, no `BOOT`/DOS65 path), and (b) reaches it but its console output is invisible over serial either way, per the same `CONSOLE=19` gap. Static source/binary inspection, not this boot check, is what §6's finding rests on.

## 6. `bios_video.asm` is back to its pre-`ad1c2fc` form — by design, not a regression

Two independent checks agree on the current state, and a third source establishes why that state is correct-as-is rather than something to fix:

**Source:** `PC6502_firmware_source/bios_video.asm` — neither `WRVID` (line 238) nor `SCROLLUP` (line 442) contains a call to `SETPAGE` (`JSR $FFF6`) anywhere in their bodies (checked by locating both label bodies and grepping for `SETPAGE` within their span). This matches the state of the source before `pe-ig4l`'s `ad1c2fc` commit, which is one of the three commits confirmed gone in §2.

**Binary provenance:** the routines in question aren't part of the ROM image at all — `dos65drv.asm:137` (`.INCLUDE "bios_video.asm"`) shows they compile into the **DOS/65 disk driver**, not `6502PCbios.asm`/`rom.hex`. The disk driver ships as part of `emulator/disk_image/disk.img`. Per §3, `disk.img` has been touched by exactly **one** commit in this repository's entire history (`af59453`, a pure add, part of the initial bootstrap) and has never been rebuilt or modified since. So the `disk.img` currently in the tree was never rebuilt with `ad1c2fc`'s change in the first place, in any commit this repo has ever had — source and shipped binary agree with each other.

**Why this is the correct state, not a gap to close:** `bd show pe-t6fr` (the bead this rollback's video work was dispatched under, in this same rig, independently checkable by anyone) records an "ABSOLUTE SCOPE RULE (no exceptions, do not ask for sign-off, the answer is always no)" for `PC6502_firmware_source/`, `DOS65_OS/`, wyrmhold, `disk.img`, and every 6502-side utility: *"hardware-verified reference artifacts — confirmed by the human to run perfectly on real physical hardware... NONE of them may be modified, ever, for any reason."* That rule was put in place specifically **because of** this saga: `ad1c2fc` was originally applied under a one-off sign-off exception, and the rollback this report investigates is the direct consequence of that exception turning out badly (per the human's own account, prior work under that carve-out "went totally off the rails" and "did unapproved work"). The exception itself was subsequently revoked, in the strongest terms, with no replacement sign-off path.

Under that standing rule, `bios_video.asm` (and everything else in `PC6502_firmware_source/`/`DOS65_OS/`) is presumed correct by construction — it is the emulator's test oracle, not a thing with bugs. So the accurate framing of this section is: **the current tree matches the hardware-verified firmware baseline the rollback was meant to restore.** No boot check in §5 observed any crash or divergence attributable to this. If a future session ever does observe the emulator crashing or behaving incorrectly while running this unmodified firmware, the correct place to look is the **emulator's own CPU/bus/MMU modeling** (`emulator/`, always in scope) for a place where it diverges from real 6502 hardware behavior — not this source file.

## 7. Summary for whoever picks this up next

- **Do not reapply `ad1c2fc` (the `SETPAGE` fix) or rebuild `disk.img` from a patched `bios_video.asm`.** Per §6, that's the specific action the human's post-rollback ruling forecloses, not a pending TODO. Any future bead whose diagnosis points at "fix `bios_video.asm`" should be treated as suspect on its face and redirected toward the emulator's own code instead.
- The pe-ict0 (a)/(b) console-routing decision is narrower than it was: (a) (a firmware/OS change) is now categorically unavailable under the ABSOLUTE SCOPE RULE regardless of sign-off; what remains open is (b) (an emulator-only stderr hint) versus simply leaving the documented, by-design `CONSOLE=19` silence as-is. Human call, not made here.
- Recommend pushing `c3aad03` to `origin/main` when convenient — no urgency, but it removes the only "exists in exactly one place" risk currently in the tree.
