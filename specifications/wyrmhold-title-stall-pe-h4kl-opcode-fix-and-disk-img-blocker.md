# Wyrmhold title-stall: 65C02 opcode fix applied; disk.img staleness independently reconfirmed as the sole remaining, out-of-scope blocker

Fix bead `pe-h4kl`, follow-up to `pe-fa4g` (closed 2026-07-26T15:27Z, commit
`9154b1a` in `worktrees/pe-fa4g`, report at
`specifications/wyrmhold-title-stall-root-cause-found.md`). That report
found two bugs; this bead's mandate was to independently re-verify both from
scratch (not trust the prior trace), fix whatever is addressable within
`emulator/` (never `disk.img`/firmware/DOS65_OS/wyrmhold), and strengthen
the gate test that had been silently checking the wrong address.

## 0. Verdict

Both of pe-fa4g's findings are independently reconfirmed, via methods that
share no code with pe-fa4g's own trace:

1. **disk.img's stale `dos65drv` dispatch table is not an emulator bug.**
   A fresh, from-scratch byte-pattern search directly against the raw
   `disk.img` file (Python, zero emulator code involved) locates the
   `DISPATCHTABLE` and reads function 20 (`FC_CHRIN`)'s entry as `$D17F`
   (bare `RTS`), not `KBD_GETKEY` (`$CC22`) — landing on the identical file
   offset (`0x3843`) as an independent address-arithmetic derivation from
   `loader.asm`'s fixed copy window. The emulator's own live bus view (MMU
   task 1 forced active, `bus.read($C043)`/`bus.read($C044)`) reads the
   exact same bytes. Raw file and emulator agree exactly — there is no
   loading/mapping divergence for this bead's requested step (c) to find and
   fix. The staleness is genuinely baked into `disk.img`'s committed
   content, not an artifact of how the emulator reads it.
2. **The emulator's CPU core was missing real 65C02 opcodes.** Now fixed
   (`emulator/src/cpu/opcodes.rs`): `PHX`/`PLX`/`PHY`/`PLY`/`STZ`
   (all 4 modes)/`BRA`/`INC A`/`DEC A`/zero-page-indirect `(zp)` addressing
   (`ADC`/`AND`/`CMP`/`EOR`/`LDA`/`ORA`/`SBC`/`STA`). Unit-tested directly
   against the CPU core (8 new tests, no firmware involved) and live-traced
   against the real ROM/disk/WYRMHOLD.COM.

**New finding beyond pe-fa4g's report:** with the opcode fix applied,
`title_screen`'s `@settle` loop now genuinely completes its real 40
iterations (previously its `DEX`/`BNE` counter was silently corrupted by the
no-op'd `PHX`/`PLX` and never reliably reached zero) and falls through to
its single `JSR drainkeys` call — proving the fix's real, positive effect on
real firmware. But `drainkeys` (`ui.asm`) then loops forever, because
`FC_CHRIN`'s stale dispatch means `A` is always `$14`, never `$FF`, so
`drainkeys`'s own `CMP #$FF / BNE @dk` exit condition can mechanically never
become true. **The stall moves from `@settle` to `drainkeys`; it does not
resolve.** Bug 1 (disk.img) is confirmed as the sole remaining blocker to
real keyboard dismissal, and it is out of scope per this repo's ABSOLUTE
SCOPE RULE (disk.img may never be modified, no exceptions).

## 1. Independent re-verification of bug 1 (steps a-c)

**(a) disk.img integrity:** `git hash-object emulator/disk_image/disk.img`
== `git rev-parse HEAD:emulator/disk_image/disk.img` ==
`57312aea8f1edd42b84329a2defb8b1c03f8b3bd`. The working-tree file is
byte-identical to the committed blob — no checkout/tooling corruption.

**(b) Raw on-disk bytes, independent of pe-fa4g's emulator trace:** the
compiled `DISPATCHTABLE` (`dos65drv.asm`/`dos65drv.lst:185`, assembled at
`$C01B`) was located in the raw `disk.img` file by searching for the
20-byte fingerprint of functions 4-13 (`dos65drv.lst:190-204`, the range
pe-fa4g's report said still matched current source) — found at exactly one
file offset, `0x3823`. From that anchor, function 20's slot (`table_base +
20*2`) is file offset `0x3843`, containing bytes `7F D1` → **`$D17F`**. This
matches a completely independent derivation via `loader.asm`'s fixed 8 KiB
boot-copy window (`dos65drv.asm`'s `.ORG $C000` maps to pre-copy address
`$4000`, i.e. a fixed `-$8000` offset per the Makefile's `srec_cat -offset
-0x8000`; the 60-sector boot payload maps disk file offset `F` directly to
CPU address `$0800+F`), which independently computes the same file offset
`0x3843`. Two unrelated methods, same answer.

**(c) Emulator's own runtime view vs. the raw bytes:** a temporary probe
(removed before this commit) forced MMU task 1 active
(`bus.write(0xEFE0, 0x01)`, matching `PAGE_ENTER`'s own behavior) and read
`bus.read(0xC043)`/`bus.read(0xC044)` directly — **`7F D1`, identical to the
raw file bytes.** No divergence exists between what's on disk and what the
emulator's bus/MMU/loading logic presents to running code. There is nothing
in `emulator/`'s disk-loading or bank-mapping logic to fix here; the
condition step (c) was written to trigger ("if raw bytes are correct but the
emulator's runtime read/dispatch resolves to $D17F anyway") does not hold.

## 2. Bug 2 fix: missing 65C02 opcodes

`emulator/src/cpu/opcodes.rs` implemented zero 65C02-specific opcodes;
every unmatched byte fell through to a 2-cycle NOP. Fixed opcodes, chosen by
auditing real usage across `PC6502_firmware_source/` and `DOS65_OS/` (not
guessed):

| Mnemonic | Opcodes | Real usage found |
|---|---|---|
| `PHX`/`PLX` | `$DA`/`$FA` | 91/70 uses — confirmed needed (title_screen's `@settle`) |
| `PHY`/`PLY` | `$5A`/`$7A` | 18/18 uses |
| `STZ` | `$64`/`$74`/`$9C`/`$9E` | 25 uses |
| `BRA` | `$80` | 175 uses |
| `INC A`/`DEC A` | `$1A`/`$3A` | 1 confirmed use (`speedscript/screen.asm:48`); `DEC A` added alongside for the same addressing-mode gap |
| `(zp)` indirect, no index | `$12/$32/$52/$72/$92/$B2/$D2/$F2` | 13 confirmed non-comment uses (`speedscript/io.asm`, `spsc.asm`) |

**Deliberately not implemented** (audited, zero genuine usage found):
`TRB`/`TSB`, `WAI`/`STP` (the only "STP" hits were an unrelated BASIC
runtime label in `run205.asm`, not the opcode), Rockwell `BBR`/`BBS`/`RMB`/
`SMB`, 65C02's `BIT` immediate/indexed extension. `JMP (abs,X)` (`$7C`) was
also skipped: its only two source occurrences
(`DOS65_OS/dos65_os/pemrbc.asm:47`, `ccm215.asm:116`) are both compiled out
by `.IFDEF DUODYNE`, a symbol never defined by this project's actual build
(`-D PC6502`, not `-D DUODYNE`) — confirmed dead code for the shipped image.

Note: `config.rs`'s `cpu_subtype` (`nmos6502`/`cmos65c02`) is still not
wired into `emulator/src/cpu/` at all (pe-fa4g already flagged this gap).
These opcodes are therefore now unconditionally active regardless of that
setting. Given the firmware's own `.PSC02` directives and this rig's
standing description of the hardware as a real 65C02 board, unconditional
65C02 behavior is the correct direction — but the config default
(`nmos6502`) is now more misleading than before this fix. Wiring
`cpu_subtype` through to gate these opcodes is a separate, pre-existing
architectural gap, not undertaken here (out of this bead's scope).

Verification: 8 new unit tests in `emulator/src/cpu/opcodes.rs` (`#[cfg(test)]
mod tests`), exercising each new opcode directly against a minimal
synthetic-memory harness — no firmware/disk.img involved. Includes a direct
regression for the original bug: `phx_plx_round_trip_preserves_x_across_clobber`
mirrors `@settle`'s exact `PHX / (X clobbered) / PLX` bracket.

## 3. Live-traced effect of the fix on real firmware

A temporary probe (removed before this commit) booted real `rom.hex` +
`disk.img`, dispatched real `WYRMHOLD.COM`, and traced `PC`/`A` while
periodically injecting real `'w'` make/break scancodes via
`Bus::push_scancode` (60,000,000-cycle budget):

```
cycle   2,539,016  WYRMHOLD dispatched (PC=$0800)
cycle   2,695,654  title_screen entered ($0824)          [+156,638 from dispatch -- matches pe-fa4g's own figure exactly]
cycle   2,860,297  @settle entered ($082C)
cycle  10,227,307  drainkeys entered ($44F0), iteration 1 [@settle's 40 real iterations completed and fell through]
...                drainkeys loops; A=$14 at every sampled iteration
cycle  60,000,000  budget exhausted: drainkeys iteration 371,439, @spin NEVER reached, new_game NEVER reached
```

`@spin` (`$083D`, immediately after the `JSR drainkeys` in source) is never
reached because `drainkeys` never returns. This is a strictly more precise
characterization than pe-fa4g's report, which observed only the pre-fix
symptom (PC dominated by `sound.asm`'s `busywait`/`mus_finewait`, i.e. stuck
*inside* `@settle`). Post-fix, the stall relocates cleanly to `drainkeys`
and stays there.

## 4. Gate test strengthened (was checking the wrong address)

`emulator/tests/wyrmhold_video_gate.rs`'s
`wyrmhold_injected_scancode_dismisses_title_and_reaches_new_game` asserted
`PC == $0824`, which is `title_screen`'s own entry address, not `new_game`'s
(`$0851`) — it passed the instant `title_screen` was entered, keypress or
not, per pe-fa4g's finding. Replaced with
`wyrmhold_settle_loop_completes_but_title_cannot_dismiss_pending_disk_img_fix`,
which asserts:
- `title_screen` ($0824) and `@settle` ($082C) are reached (sanity).
- `drainkeys` ($44F0) is reached — **the real, positive regression coverage
  for this bead's opcode fix**: if `PHX`/`PLX` ever regress back to no-ops,
  `@settle` stops terminating and this assertion fails with a message
  pointing at `opcodes.rs`.
- `new_game` ($0851) is **not** reached, and `A` is stuck at `$14` at the
  end of the budget — the honest current limit. The panic message on this
  assertion explains that if it ever starts failing, it means someone fixed
  disk.img's dispatch table, and the test should be updated to require real
  dismissal instead.

All 61 tests pass (`cargo test --release` with real `PC6502_ROM_HEX`/
`PC6502_DISK_IMG`): 15 unit (8 new), 4 config, 1 m1, 7 m2, 2 m3, 2 m4, 4 m5,
10 m6, 6 m7, 8 m8, 2 wyrmhold_video_gate.

## 5. Live cross-process verification (real server, real WS, separate process)

Per this bead's verification bar (not gate-tests alone): launched the real
release binary via `scripts/run-console-video.sh`'s exact documented flow
(`config/default.toml` with only `video_addr` overridden to a distinct port
to avoid colliding with other concurrent sandbox tenants), drove the console
interactively (Supermon banner → `G FB9A` → DOS/65 `A>` → `WYRMHOLD`), then
launched a **genuinely separate OS process** (a small standalone Rust binary
using this crate's own `tungstenite` dependency, matching pe-fa4g's
precedent) that connected over a real TCP socket to the server's `/ws`
endpoint at this host's real LAN IP (`192.168.0.108`, not `127.0.0.1`) and
sent real `'w'` make/break scancode bytes every 200ms for 90 seconds (449
key events).

**Limitation, stated plainly:** this sandboxed environment does not provide
a second physical or virtual machine to test from. A real separate OS
process connecting over the host's real bound network interface/IP is the
closest available approximation, not literal cross-machine testing. The
result would not be expected to differ if a true second machine were
available, since §1-§3 above already establish the blocker is fully
deterministic and independent of how the keystroke arrives.

**Result:** `/frame`'s hash changed once, 2 seconds into the keysend window
(consistent with `chargen_init`/`draw_title_scene`'s own progressive VRAM
painting, per the pre-existing
`wyrmhold_startup_uploads_chargen_and_paints_title_scene_to_video_card`
test), then remained completely stable for the rest of the 90-second window
despite all 449 real keypresses. (Frame-hash comparison is noted in this
rig's own history as prone to false positives when used alone — it is used
here only as corroboration of the already-conclusive PC/A trace in §3, not
as the primary evidence.) Consistent with the library-level finding: title
screen does not dismiss.

## 6. Cleanup

All temporary instrumentation removed before this commit (net diff to
`emulator/src/*.rs` beyond the intended opcode fix is empty; no `examples/`
additions remain): the disk-comparison/dispatch-table probe, the
post-fix PC/A tracer, and the standalone WS keysender client. `git status
--short` is clean apart from this bead's two intended file changes
(`emulator/src/cpu/opcodes.rs`, `emulator/tests/wyrmhold_video_gate.rs`).

## 7. What remains

Exactly what pe-fa4g's report already recommended, unchanged: regenerating
or surgically repatching `disk.img`'s embedded `dos65drv` driver blob (the
same shape as `pe-laqj`'s pre-rollback fix) is the only remaining step to
make `wyrmhold`'s title screen dismiss on a real keypress. This repo's
ABSOLUTE SCOPE RULE forbids that change "no exceptions," so it is not
attempted here, and per that rule's own instruction this is not being
re-raised as a request to change the rule — it is simply the accurate
record of what remains. Whoever is authorized to scope that follow-up has,
via this bead, byte-exact confirmation of both the target offset (`disk.img`
file offset `0x3843`, currently `7F D1`, needs to become `22 CC` to point at
`KBD_GETKEY` `$CC22`) and a gate test already in place that will immediately
and clearly signal success the moment that fix lands.
