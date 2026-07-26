# dos65drv dispatch-table location/structure audit (pe-1i0n, diagnostic-only)

## Mandate and why this bead exists

Follow-up to pe-h4kl (closed 2026-07-26, commit `1efe44d`) and the
pe-t6fr → pe-ufta → pe-ke69 → pe-eqzs → pe-ikj3 → pe-5eem → pe-fa4g → pe-h4kl
wyrmhold-keyboard saga (10 occurrences). pe-fa4g and pe-h4kl both concluded
`disk.img`'s `dos65drv` dispatch table entry for function 20 (`FC_CHRIN`)
is `$D17F` (a bare RTS) instead of `$CC22` (`KBD_GETKEY`), located at file
offset `0x3843`, via **two methods that both leaned on the emulator's own
disk-image-loading/bank-switching/sector-mapping logic to know where to
look** (a raw-file byte-pattern search, and the emulator's live bus view
with MMU task 1 forced). This bead's mandate: re-derive the table's true
on-disk location and entry structure **using only `dos65drv.asm`'s own
source, build recipe, and ROM boot code — never the emulator's bus/MMU/disk
code** — then separately trace the emulator's actual reading logic, and
report any divergence. Diagnostic only; no files were modified anywhere in
the repository (`emulator/` included) to produce this report.

**Bottom line: no divergence found.** The table's location, structure, and
the emulator's reading path are all independently confirmed correct — 18 of
69 entries match the current source's compiled addresses *exactly, byte for
byte, at the exact predicted absolute address*, which rules out a
location/stride bug with very high confidence. The dispatch-table content
difference from pe-fa4g/pe-h4kl is real, but it has a precise, fully
source-traceable explanation that is *more specific* than "stale/corrupted":
`disk.img`'s compiled `dos65drv` blob predates the video-card and
second-generation keyboard driver work, and a **build artifact already
sitting in this repository (`pcdos65.s19`) already contains the corrected
table** — the open question this raises for Dan is flagged at the end.

## 1. Independently-derived table location and structure

Sources used (all read-only; none is emulator code):

- `PC6502_firmware_source/dos65drv.asm` — driver source
- `PC6502_firmware_source/dos65drv.lst` — ca65 assembler listing (ground
  truth for assembled addresses; generated mechanically from the `.asm`
  file, not hand-derived)
- `PC6502_firmware_source/Makefile` — documents the build/link/compose
  recipe
- `PC6502_firmware_source/loader.asm` — the boot-time relocator
- `PC6502_firmware_source/dos65.cfg` — ld65 linker segment config
- `PC6502_firmware_source/bios_ide.asm` — ROM boot-sector-read code
- `DOS65_OS/dos65_os/dosdefn.asm` — `hstbuf` staging-buffer definition

### 1a. Assembled address (dos65drv.asm / dos65drv.lst)

`dos65drv.asm:12-13` places the `DRIVERS` segment at `.ORG $C000`
(`dos65.cfg:14` confirms: `DRIVERS: load = MAIN, start=$C000`). The
dispatcher (`dos65drv.asm:21-39`) precedes the table; the table itself
starts immediately after:

```
dos65drv.lst:185   00C01B  1               DISPATCHTABLE:
dos65drv.lst:186   00C01B  1  4E D5        .WORD DFT_CONSOLE   ; FUNCTION 00
```

`DISPATCHTABLE` = **`$C01B`**, confirmed by the assembler itself (not
computed by hand). Each entry is a `.WORD` (2 bytes, little-endian),
0-indexed by function number, 69 entries (functions 0–68,
`dos65drv.asm:41-123`). Entry *N* is therefore at `$C01B + 2N`. Function 20
(`FC_CHRIN`) → `$C01B + 40 = $C043`:

```
dos65drv.lst:210   00C043  1  22 CC        .WORD KBD_GETKEY  ; FUNCTION 20 - READ KEYBOARD
```

i.e. the **current source** intends function 20 → `$CC22` (`KBD_GETKEY`).

### 1b. Assembled address → boot-image staging address (Makefile)

`PC6502_firmware_source/Makefile`'s `pcdos65.s19` recipe composes three
components. The relevant line:

```makefile
srec_cat  dos65drv.s19  -offset -0x8000  -o dos65_loader.3 --Data-Only
```

The `DRIVERS` segment (assembled at `$C000`) is re-based by `-0x8000` when
staged into the combined boot image — i.e. staged address = assembled
address − `$8000`. `DISPATCHTABLE` stages at `$C01B − $8000 = $401B`;
function 20's entry stages at `$C043 − $8000 = $4043`.

### 1c. Staging address → CPU address at boot (loader.asm)

`PC6502_firmware_source/loader.asm:56-81` (`LOOP2`, "copy DRIVERS to $C000,
task 01"): source pointer starts at `$4000`, destination at `$C000`, active
task switched to `01` (`PC6502_ACT_TASK`, line 64), copies byte-for-byte
until the destination high byte reaches `$E0` — i.e. copies exactly `$2000`
(8 KiB) bytes, `$4000`–`$5FFF` → `$C000`–`$DFFF` (task 1). This is a
straight, position-preserving copy: staged address `$4000+K` → CPU address
`$C000+K` in task 1. No permutation.

### 1d. Boot-image staging address → raw disk.img file offset (bios_ide.asm ROM boot code)

Independent of the loader, the ROM's own boot code
(`PC6502_firmware_source/bios_ide.asm:626-667`, `BOOT`/`BOOT1`) is where the
staging image *itself* comes from disk:

- `debcyll=debcylm=debsehd=currentDrive=0` → LBA 0, drive master
  (`bios_ide.asm:629-633`)
- `DEST = $0800` (line 638-639), `SRC = $0400` (`hstbuf`, confirmed at
  `DOS65_OS/dos65_os/dosdefn.asm:19`)
- Loop: `IDE_READ_SECTOR` (one 512-byte sector into `hstbuf`) → copy 512
  bytes `hstbuf→DEST` → `INC debsehd` (next LBA) → repeat until
  `DEST+1 == $80` (i.e. `DEST == $8000`), then `JMP $0800`
  (`bios_ide.asm:641-667`)
- `IDE_READ_SECTOR` → `IDE_SETUP_LBA` (`bios_ide.asm:309-310, 600-622`)
  confirms `debsehd`/`debcyll`/`debcylm` load `XTIDE_LBALOW/MID/HI`
  directly — a literal LBA, no translation.

This is exactly 60 sequential sector reads (LBA 0–59, 512 bytes each =
30,720 bytes), copied byte-for-byte and in strict LBA order into
`$0800`–`$7FFF`. **This gives a linear, headerless mapping:
`disk.img_file_offset = cpu_address − 0x0800`, valid for `cpu_address` in
`[0x0800, 0x8000)`.** (This independently reproduces, from ROM source
directly rather than by citation, what `specifications/dos65-expectations.md`
and `specifications/rom-reset.md` already documented — good corroboration,
not the basis of this derivation.)

### 1e. Composed formula and independent verification

Chaining 1a–1d: for any CPU address `A` in the `DRIVERS` segment
(`$C000`–`$DFFF`, task 1), `disk.img_file_offset(A) = A − 0x8000 − 0x0800 =
A − 0x8800`.

- `DISPATCHTABLE` (`$C01B`) → file offset **`0x381B`**
- Function 20 entry (`$C043`) → file offset **`0x3843`**

This **independently reproduces pe-h4kl's `0x3843`** — but via a completely
different method (source/build/ROM-boot arithmetic, zero emulator code, zero
reuse of any prior bead's search or trace) rather than confirming it by
re-running the same computation.

Direct verification with `xxd` (not the emulator) at the derived offset,
cross-referenced against a full 69-entry parse of `dos65drv.lst` (script-based,
not eyeballed — see §3): **18 of 69 entries match the current source's
compiled target address exactly**, at exactly the predicted absolute file
position, spread across three widely-separated clusters in the table
(functions 4–13, 35–36, 60–65). A wrong table location or wrong entry
stride cannot produce 18 exact hits at predicted addresses by coincidence —
this confirms the location and structure precisely.

## 2. Emulator's actual disk-loading / offset-computation logic

Traced end-to-end through the emulator's source. Summary finding: **there
is no reusable "CPU address ↔ disk.img offset" formula anywhere in the
emulator to be wrong.** The dispatch table's presence in emulated RAM is an
*emergent property* of faithfully emulating unmodified ROM/firmware code
plus one trivial sector-read primitive — structurally the same kind of
mechanism as real hardware, not a computed shortcut.

- **`emulator/src/disk.rs:27-34`** (`DiskImage::read_sector`): `let offset =
  lba as usize * SECTOR_SIZE; sector.copy_from_slice(&self.data[offset..offset
  + SECTOR_SIZE])`. A trivial, headerless, `lba*512` slice — no assumptions
  beyond "disk.img byte 0 is LBA 0 byte 0," matching §1d exactly. This is the
  *only* place disk.img bytes ever enter the emulator.
- **`emulator/src/xt_ide.rs:171-194`** (`XtIde::execute_command`, READ
  SECTORS `$20` case): calls `disk.read_sector(lba)` where `lba` comes from
  `lba_addr()` (`xt_ide.rs:252-257`), built from the four LBA registers —
  which firmware sets via real `$E306`/`$E308`/`$E30A`/`$E30C` port writes
  (`bus.rs:172-173` routes `$E300-$E330` to `xt_ide.write`). No shortcut:
  the CPU must actually execute the ATA protocol.
- **`emulator/src/bus.rs:52-66`** (`Bus::new`): `ram: vec![0u8; 512*1024]`
  (starts all-zero); `disk` is wired *only* into `xt_ide: XtIde::new(disk,
  open_bus)`. There is no code path anywhere that pre-populates `ram` from
  `disk.img` directly.
- **`emulator/src/mmu.rs:63-78`** (`Mmu::translate`/`translate_addr`): a
  generic 4 KiB-page table lookup (`map[task*16 + logical_page]`), driven
  entirely by whatever page values firmware writes to the `$EFD0-$EFDF` edit
  window. No special-casing for task 1, `$C000`, or anything
  driver/dispatch-table-related.
- **`emulator/tests/wyrmhold_video_gate.rs:117-158`** (`boot_to_a_prompt`,
  used by this and prior beads' "live bus view" checks): constructs a real
  `Machine` from `rom.hex` + `disk.img`, calls `cpu.reset()`, then
  `machine.step_one()` in a loop until "A>" appears — i.e. genuine
  cycle-by-cycle CPU emulation of the *unmodified* boot chain traced in §1,
  not a shortcut.

A repo-wide search for the specific offsets (`0x3843`, `$C01B`, `$C043`,
`DISPATCHTABLE`) inside `emulator/src/` returns **zero hits** — those
values exist only in test-file comments narrating prior beads' findings,
confirming no such formula was ever hardcoded into the emulator to begin
with.

## 3. Comparison: full 69-entry table

Script-based comparison (not manual/eyeballed): parsed all 69
`.WORD ...  ; FUNCTION NN` lines from `dos65drv.lst` for their current
assembled target address, then read `disk.img` at `0x381B + 2N` for each
function `N` (0–68).

| Functions | disk.img content | Current source expects | Verdict |
|---|---|---|---|
| 4–13, 35–36, 60–65 (18 entries) | exact match | exact match | **Identical, byte-for-byte, at predicted absolute address** |
| 34, 50–55 (7 entries) | real, distinct addresses, each exactly `0x46` (70 bytes) lower than current source | `LPT_OUT`, `RTC_*` | Present and implemented in both builds; a small, unrelated, uniform 70-byte address drift (some unrelated code between these routines grew by 70 bytes since) |
| 0–3 (4 entries) | `$D16C` uniformly | `$D54E` (`DFT_CONSOLE`) | Old build's `DFT_CONSOLE` address — off by 994 bytes, see below |
| 14–33, 37–49, 56–59, 66–68 (30 entries) | **`$D17F` uniformly**, regardless of what current source expects at that slot (`WRVID`, `KBD_GETKEY`, `KBD_GETKEYB`, `KBD_GETSTATUS`, `VIDEOINIT`, `SETXY`, `CLEARSCREEN`, `SETCOLOR`, `SCROLLUP`, `SETMODE`, cursor-paint, DSKY, floppy, `drv_noop`) | many distinct real addresses | Old build routed *all* of these slots to one shared placeholder |

The `$D17F` cluster is the important one, and it is now precisely
explained rather than merely observed. Disassembling the old build's
`DFT_CONSOLE` routine directly from `disk.img` bytes at CPU `$D16C`
(file offset `0x496C`) against `dos65drv.asm:146-157`'s source line-by-line:

```
8d 7e d1     STA $D17E        ; STA drvtmp
a5 3a        LDA $3A          ; LDA CONSOLE  (CONSOLE = zp $3A)
18           CLC
65 32        ADC $32          ; ADC farfunct (farfunct = zp $32)
85 32        STA $32          ; STA farfunct
68           PLA
68           PLA
ad 7e d1     LDA $D17E        ; LDA drvtmp
4c 00 c0     JMP $C000        ; JMP FUNCTION_DISPATCHER1 ($C000, segment start, stable)
00           .BYTE $00        ; drvtmp:  (data byte, at $D17E)
60           RTS              ; <-- drv_noop:  lands EXACTLY at $D17F
```

Every byte matches `dos65drv.asm` instruction-for-instruction. **`$D17F` in
the old build is not a random "stray" address — it is that build's
compiled address for `drv_noop:`** (`dos65drv.asm:159-160`, `RTS`), which
falls immediately after `DFT_CONSOLE`'s trailing `drvtmp` byte purely as a
consequence of `DFT_CONSOLE`'s size and position at that time. `drv_noop` is
itself a real, intentional label in the current source too — it is exactly
what functions 24–33/40–49/66–68 correctly point to *today*. This means:
**in whatever version of `dos65drv.asm`/`bios_video.asm`/`bios_multi.asm`
produced `disk.img`'s driver blob, the 30 now-video/keyboard-2/DSKY/floppy
dispatch slots were themselves also assigned to `drv_noop`** — i.e. these
were reserved-but-unimplemented placeholder slots at that time, not
corrupted entries. The 994-byte address drift on `DFT_CONSOLE` (defined
after all `.INCLUDE`s, `dos65drv.asm:146`) is the cumulative footprint of
whatever real code was later added to implement those slots (chiefly
`bios_video.asm`/`bios_multi.asm` growth) — fully consistent with, not
contradicting, the rest of this picture.

**Conclusion: no divergence between the independently-derived table
location/structure and the emulator's reading logic.** The location
(`$C01B`/file offset `0x381B`), stride (2 bytes), count (69), and endianness
(little-endian) are all confirmed exactly, three separate ways: (a) source
+ build-recipe + ROM-boot arithmetic (§1), (b) 18 exact byte-for-byte hits
at predicted absolute addresses (§3), and (c) a complete, error-free
instruction-level disassembly match of an entire old-build routine landing
precisely on another real, named label (`drv_noop`) at the exact predicted
address. The content difference from current source is real, but it is
squarely a build/deployment-provenance fact about what was compiled into
`disk.img` — not a location, stride, or emulator-logic bug of any kind.

## 4. New, more actionable finding: the fix is already built

`emulator/disk_image/pcdos65.s19` (the intermediate linked S-record image,
committed in the **same commit**, `af59453`, as `disk.img` and `rom.hex`)
already contains the **current, corrected** dispatch table. Parsing its
S-records directly (independent of the emulator) at the same staged address
(`$401B` + `2N`, per §1b):

| Function | pcdos65.s19 content | Matches current source? |
|---|---|---|
| 0 (`DFT_CONSOLE`) | `$D54E` | Yes — current, not old |
| 14 (`ESPVIDEOOUT`) | `$C93D` | Yes — current, not old |
| 20 (`KBD_GETKEY`, the function pe-fa4g/pe-h4kl focused on) | `$CC22` | **Yes — already correct** |
| 35 (`KBD_GETKEY`, old slot) | `$CC22` | Yes |

`disk.img` and `pcdos65.s19` were added to this repository together, in one
commit, by Dan, with a generic message (`"-more work"`, 2026-07-03). They
simply reflect two different snapshots: `disk.img` is a **dump of the
physical hardware's currently-installed driver** (older), while
`pcdos65.s19` is a **fresh rebuild from the `PC6502_firmware_source/` tree
as it stood that day** (newer, includes the video-card/keyboard-2 work).
They were never meant to be byte-identical at commit time; nothing here
implies either one is "broken."

This matters for scoping any future fix: **no rebuild step is needed.** A
byte-for-byte-correct `dos65drv` driver blob already exists in-tree at
`emulator/disk_image/pcdos65.s19`. The only remaining mechanical step would
be writing its `DRIVERS`-segment bytes into `disk.img`'s boot region — which
remains squarely forbidden by the standing ABSOLUTE SCOPE RULE, and is
**not attempted here**, per this bead's explicit diagnostic-only mandate.

## Open question for Dan (flagged, not decided by this bead)

The "NEWLY CONFIRMED FACT" driving this bead states `disk.img` is a literal
sector-for-sector dump taken directly from the real, working hardware, and
is therefore correct by construction. Taken together with §3–4 above, the
straightforward reading is: **the physical 6502 hardware's currently-dumped
disk state predates the video-card and second-generation keyboard driver
implementation.** If wyrmhold's real-hardware binary calls `FARCALL
FC_CHRIN` the same way the copy on this disk image does, then **the real
machine would also fail to dismiss wyrmhold's title screen via keyboard
with this exact disk** — meaning this may not be a bug anywhere in scope
(not `emulator/`, not `disk.img`-as-corruption) but a faithful, correct
emulation of the real system's actual current state, consistent with this
project's standing fidelity-over-test-app-pass/fail goal.

This bead cannot and does not confirm that inference against the actual
physical hardware — it only establishes that `disk.img`'s content is
internally self-consistent with "compiled before `bios_video.asm`/
`bios_multi.asm`'s current driver work landed," not corrupted or
misread. Two possibilities this project may want to distinguish, both
consistent with everything found here:

1. The physical hardware was never re-flashed with the newer driver after
   `bios_video.asm`/`bios_multi.asm` grew video-card/keyboard-2 support, and
   is not expected to dismiss wyrmhold's title screen via keyboard today
   either — in which case the emulator is already behaving correctly and
   there is nothing to fix for *this* symptom specifically.
2. The physical hardware was supposed to have been re-flashed and re-dumped
   after that driver work, and this `disk.img` is simply an overdue/stale
   capture — in which case the fix is exactly what §4 describes (write
   `pcdos65.s19`'s already-correct driver blob into `disk.img`), gated on
   whoever owns that hardware/dump process, not on any code change here.

Flagging this distinction for Dan rather than guessing which applies.

## Scope compliance

Diagnostic only. No files were modified in `firmware`/`DOS65_OS`/`wyrmhold`/
`disk.img`/`emulator/` to produce this report — read-only access only
(`xxd`, `git show`, Python parsing scripts run against copies of the bytes
in memory, no file writes). The only new file is this report itself.
