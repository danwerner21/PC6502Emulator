# ISA Multi I/O Card - Programmer's Reference

This document covers everything software needs to drive the ISA Multi I/O card: how the card
appears on the bus, the I/O map, every register, the interrupt options and the power-on state of
each port.

Applies to board revision v1.1 (schematic dated 2025-07-19).

---

## 1. How the card works

The card has three independent ports on one 8-bit ISA board:

* **A parallel printer port.** A standard PC style port (SPP) with a bidirectional data register,
  built from 74LS374 latches and 74LS244 buffers.
* **A PS/2 keyboard and mouse controller.** An 8042 compatible controller chip (U11) with its own
  firmware. Software talks to it with the usual 8042 data, status and command registers.
* **A Commodore IEC serial port.** Three output bits and two input bits on the IEC lines (ATN, CLK
  and DATA). There is no serial chip: software does the whole IEC protocol by setting and reading
  the lines.

What this means for software:

* **I/O space only.** The card uses no memory space and no DMA. All registers are I/O ports.
* **Not at the PC standard addresses.** The card sits in one 32 byte block chosen by switches. The
  parallel port and keyboard controller can't be placed at `378`/`278` or `60`/`64`, so BIOS and DOS
  drivers won't find them. Use your own driver.
* **No wait states.** The card never drives IO CH READY, so every access runs at full bus speed.
  The keyboard controller has its own handshake through its status register
  ([section 7.2](#72-status-register-read-1f)).
* **Output latches aren't reset.** The parallel port and IEC output latches come up holding random
  values. Write them first thing at start-up ([section 5](#5-power-on-state)).

## 2. Selecting the I/O address

The card decodes a 32 byte block of ISA I/O space. Address lines A9-A5 are compared against DIP
switch SW1, so the block can start at any multiple of `$20` from `000` to `3E0`.

| SW1 switch | Address line |
|------------|--------------|
| 1          | A9           |
| 2          | A8           |
| 3          | A7           |
| 4          | A6           |
| 5          | A5           |

A switch that is **ON** (closed) matches a **0** on that address line. A switch that is **OFF**
(open) matches a **1**.

| Base  | SW1 1 2 3 4 5         |
|-------|-----------------------|
| `280` | OFF ON  OFF ON  ON    |
| `2A0` | OFF ON  OFF ON  OFF   |
| `300` | OFF OFF ON  ON  ON    |
| `320` | OFF OFF ON  ON  OFF   |
| `340` | OFF OFF ON  OFF ON    |
| `3E0` | OFF OFF OFF OFF OFF   |

Pick a block that nothing else in the system uses. On a PC, `300` and `320` are usually free.
Avoid `360` (LPT1 at `378`), `3A0` (LPT at `3BC`) and `3E0` (COM1 and the floppy controller).

Only A9-A0 are decoded, so the card also answers at every 1 KB alias of its block. With the base
at `300` it also responds at `700`, `B00`, `F00` and so on. This is normal for ISA cards.

**All addresses in the rest of this document are offsets from the base.** For example, with the
base at `300`, offset `$1E` is I/O port `31E`.

## 3. I/O map

| Offset        | Read                              | Write                             |
|---------------|-----------------------------------|-----------------------------------|
| `$00`         | IEC lines in                      | IEC lines out                     |
| `$01`-`$0F`   | same as `$00`                     | same as `$00`                     |
| `$10`         | Parallel data (pins)              | Parallel data latch               |
| `$11`         | Parallel status                   | (ignored)                         |
| `$12`         | Parallel control (read back)      | Parallel control latch            |
| `$13`         | (nothing drives the bus)          | (ignored)                         |
| `$14`-`$1D`   | (nothing drives the bus)          | (ignored)                         |
| `$1E`         | Keyboard controller data          | Keyboard controller data          |
| `$1F`         | Keyboard controller status        | Keyboard controller command       |

The IEC port only decodes A4, so it appears at all 16 offsets `$00`-`$0F`. Use `$00`.

The parallel port uses the same register layout as a PC parallel port: data, status, control. The
keyboard controller uses data at `$1E` and status/command at `$1F`, in place of the PC's `60` and
`64`.

Reads from unused offsets return whatever floats on the data bus, usually `$FF`.

## 4. Interrupts

Each of the parallel port and the keyboard controller has a 2x6 jumper header that connects its
interrupt to one ISA IRQ line. Fit at most one jumper on each header.

| Jumper pins | IRQ  |
|-------------|------|
| 1-12        | IRQ2 |
| 2-11        | IRQ3 |
| 3-10        | IRQ4 |
| 4-9         | IRQ5 |
| 5-8         | IRQ6 |
| 6-7         | IRQ7 |

| Header | Source                                                                  |
|--------|-------------------------------------------------------------------------|
| J2     | Keyboard controller: keyboard **or** mouse byte waiting ([7.5](#75-interrupts)) |
| J5     | Parallel port (**not driven** on v1.1, see below)                        |

* The interrupt is **active high** and driven by a totem-pole gate, so the IRQ line can't be shared
  with another card. Choose an IRQ that nothing else uses.
* The keyboard and mouse interrupts are ORed together onto one IRQ. The handler tells them apart
  with status bit 5.
* **The parallel port can't interrupt.** On the v1.1 board nothing drives the J5 net: ACK isn't
  wired to it, and control bit 4 only stores a value. J5 just connects the INT LED (D5) to the
  chosen IRQ line. Leave J5 open and poll the status register.

## 5. Power-on state

| Item                         | State at power-on                                           |
|------------------------------|-------------------------------------------------------------|
| Parallel data latch          | **random**                                                  |
| Parallel control latch       | **random**: STROBE, AUTOFEED, INIT and SELECT IN may be asserted, and the data outputs may be off |
| IEC output latch             | **random**: ATN, CLK or DATA may be held low                |
| Keyboard controller          | reset by the ISA RESET line, then runs its own firmware     |

The ISA RESET line resets only the keyboard controller. The parallel and IEC latches keep whatever
they powered up with until software writes them. A random IEC latch can hold the IEC bus and hang
the drives on it, and a random control latch can send a printer a stray strobe or reset.

**At start-up, write these before doing anything else:**

| Offset | Value  | Effect                                                         |
|--------|--------|----------------------------------------------------------------|
| `$00`  | `$00`  | release ATN, CLK and DATA                                      |
| `$10`  | `$00`  | data lines low                                                 |
| `$12`  | `$0C`  | STROBE off, AUTOFEED off, INIT released, SELECT IN on, data outputs on |

To reset the printer at the same time, write `$08` to `$12` first, wait at least 50 us, then
write `$0C` ([example 11.1](#111-parallel-port-initialization)).

## 6. Parallel port

A standard SPP port with a bidirectional data register (PS/2 style). There is no EPP or ECP mode.

### 6.1 Register summary

| Offset | Read                                  | Write                    |
|--------|---------------------------------------|--------------------------|
| `$10`  | Data lines, as seen on the connector  | Data latch               |
| `$11`  | Status                                | (ignored)                |
| `$12`  | Control (read back)                   | Control latch            |

### 6.2 Data register (`$10`)

Writing stores a byte in the data latch, which drives data lines D0-D7 when the outputs are on
(control bit 5 = 0).

Reading returns the levels on the data lines at the connector. With the outputs on, that is the
value last written (unless something outside is fighting it). With the outputs off (control bit 5 =
1), it is whatever the device at the other end is driving.

### 6.3 Status register (`$11`, read only)

| Bit | Signal        | Connector (DB25) | Meaning                                       |
|-----|---------------|------------------|-----------------------------------------------|
| 7   | /BUSY         | 11               | **inverted**: 1 = printer ready, 0 = busy     |
| 6   | /ACK          | 10               | 0 while the printer pulses acknowledge        |
| 5   | PAPER OUT     | 12               | 1 = out of paper                              |
| 4   | SELECT        | 13               | 1 = printer online                            |
| 3   | /ERROR        | 15               | 0 = printer error                             |
| 2-0 | -             | -                | always 0                                      |

This is the same layout as a PC parallel port. Bits 3-6 show the line level as it is on the cable;
bit 7 is inverted on the card, as on a PC.

### 6.4 Control register (`$12`)

| Bit | Signal     | Connector (DB25) | Write 1 means                                   |
|-----|------------|------------------|-------------------------------------------------|
| 0   | /STROBE    | 1                | strobe on (line pulled low)                     |
| 1   | /AUTOFEED  | 14               | auto line feed on (line pulled low)             |
| 2   | /INIT      | 16               | **not inverted**: 1 = released, 0 = reset printer |
| 3   | /SELECT IN | 17               | select printer (line pulled low)                |
| 4   | -          | -                | stored and read back only, no effect ([section 4](#4-interrupts)) |
| 5   | direction  | -                | data outputs off, data register reads the other end |
| 6   | STATUS0    | header pin 26    | STATUS0 output high, STATUS0 LED (D2) on        |
| 7   | STATUS1    | -                | STATUS1 LED (D3) on                             |

Bits 0-3 follow the PC convention, so PC printer code works unchanged once the port address is
changed. STROBE, AUTOFEED, INIT and SELECT IN are open-collector outputs with 4.7k pull-ups.

Reading `$12` returns:

* bits 0-3: the **line levels** on the cable, in the same sense as the write (1 = asserted, except
  INIT where 1 = high). Because the lines are open collector, a device can pull them low too.
* bits 4-7: the latch, as last written.

Bits 6 and 7 are spare outputs. Bit 6 drives pin 26 of the 26-pin header, which doesn't reach a
standard DB25 connector, and lights LED D2. Bit 7 only lights LED D3. Use them as status lights or
debug outputs. Keep a copy of the control byte in software so writes for printing don't change
them.

### 6.5 Printing a byte

1. Wait until status bit 7 = 1 (not busy).
2. Write the byte to `$10`.
3. Set control bit 0 (strobe on), then clear it. Keep the strobe on for at least 1 us.

Each ISA I/O cycle takes about 1 us, so on most hosts a set followed by a clear is already long
enough, but a short delay is safer ([example 11.2](#112-printing)).

### 6.6 Reading data in (bidirectional mode)

1. Set control bit 5. The card stops driving D0-D7.
2. Read `$10` to get the byte the other device is driving.
3. Clear bit 5 to drive the lines again.

Don't let both ends drive the data lines at the same time. The data outputs have 27 ohm series
resistors, which limit but don't prevent damage from a fight.

### 6.7 Connector

The port comes out on a 26-pin header (P1) wired for an IDC ribbon to a DB25 female connector, as
on PC I/O cards. Header pin *n* goes to DB25 pin (*n*+1)/2 for odd *n*, and 13 + *n*/2 for even *n*.

| Header | DB25 | Signal     | Header | DB25 | Signal     |
|--------|------|------------|--------|------|------------|
| 1      | 1    | /STROBE    | 2      | 14   | /AUTOFEED  |
| 3      | 2    | D0         | 4      | 15   | /ERROR     |
| 5      | 3    | D1         | 6      | 16   | /INIT      |
| 7      | 4    | D2         | 8      | 17   | /SELECT IN |
| 9      | 5    | D3         | 10     | 18   | GND        |
| 11     | 6    | D4         | 12     | 19   | GND        |
| 13     | 7    | D5         | 14     | 20   | GND        |
| 15     | 8    | D6         | 16     | 21   | GND        |
| 17     | 9    | D7         | 18     | 22   | GND        |
| 19     | 10   | /ACK       | 20     | 23   | GND        |
| 21     | 11   | BUSY       | 22     | 24   | GND        |
| 23     | 12   | PAPER OUT  | 24     | 25   | GND        |
| 25     | 13   | SELECT     | 26     | -    | STATUS0    |

## 7. Keyboard and mouse controller

The controller is an 8042 compatible keyboard controller chip with PS/2 mouse support, clocked at
8 MHz. It is wired the same way as on a PS/2 or AT motherboard, so the standard 8042 programming
model applies. It runs its own firmware: the host sends it commands and reads back bytes, and it
does all the PS/2 clocking and framing itself.

| Chip                         | Status                            |
|------------------------------|-----------------------------------|
| VIA VT82C42N                 | known to work                     |
| Holtek HT6542B               | likely to work, untested          |
| Western Digital 83C42        | likely to work, untested          |
| SMSC KBD42W11                | likely to work, untested          |
| Intel 8042 and PC/AT era clones | **don't work**                 |

The keyboard plugs into J4 and the mouse into J3. Both are standard 6-pin mini-DIN connectors.

### 7.1 Registers

| Offset | Read                                | Write                                       |
|--------|-------------------------------------|---------------------------------------------|
| `$1E`  | Output buffer: next byte from the controller, keyboard or mouse | Input buffer: data for the controller or keyboard |
| `$1F`  | Status register                     | Command to the controller                   |

These are the PC's ports `60` and `64`.

### 7.2 Status register (read `$1F`)

| Bit | Name             | Meaning                                                       |
|-----|------------------|---------------------------------------------------------------|
| 0   | OBF              | 1 = a byte is waiting in the output buffer: read `$1E`        |
| 1   | IBF              | 1 = the controller hasn't taken the last byte written yet: don't write |
| 2   | SYS              | system flag, set by the controller after a good self test     |
| 3   | A2               | 1 = last write was a command (`$1F`), 0 = data (`$1E`)        |
| 4   | INH              | keyboard lock input; not connected on this card, ignore it    |
| 5   | AUXB             | 1 = the byte in the output buffer came from the mouse         |
| 6   | TIMEOUT          | timeout talking to a device                                   |
| 7   | PARITY           | parity error on the last byte received                        |

**Handshake.** Before every write to `$1E` or `$1F`, wait until IBF = 0. Before every read of
`$1E`, wait until OBF = 1. Always use a timeout, in case nothing is plugged in.

### 7.3 Controller commands (write `$1F`)

The most useful commands. Bytes that follow a command go to `$1E`; replies come back in `$1E`.

| Command | Action                                       | Data / reply                         |
|---------|----------------------------------------------|--------------------------------------|
| `$20`   | Read the command byte                        | reply: command byte                  |
| `$60`   | Write the command byte                       | then write the byte to `$1E`         |
| `$A7`   | Disable the mouse port                       |                                      |
| `$A8`   | Enable the mouse port                        |                                      |
| `$A9`   | Test the mouse port                          | reply: `$00` = OK                    |
| `$AA`   | Controller self test                         | reply: `$55` = OK                    |
| `$AB`   | Test the keyboard port                       | reply: `$00` = OK                    |
| `$AD`   | Disable the keyboard port                    |                                      |
| `$AE`   | Enable the keyboard port                     |                                      |
| `$D4`   | Send the next data byte to the mouse         | then write the byte to `$1E`         |

**Don't use `$D1` (write output port) or the pulse commands `$F0`-`$FF`.** On this card the
controller's output port pins drive the keyboard and mouse clock and data lines. (On a PC those
commands control the A20 gate and the CPU reset, which this card doesn't have.)

### 7.4 Command byte

Read with `$20`, write with `$60`.

| Bit | Meaning                                                                         |
|-----|---------------------------------------------------------------------------------|
| 0   | 1 = interrupt when a keyboard byte arrives                                      |
| 1   | 1 = interrupt when a mouse byte arrives                                         |
| 2   | system flag (copied to status bit 2)                                            |
| 3   | write 0                                                                         |
| 4   | 1 = keyboard port disabled                                                      |
| 5   | 1 = mouse port disabled                                                         |
| 6   | 1 = translate keyboard scan codes from set 2 to set 1 (XT style)                |
| 7   | write 0                                                                         |

The power-on value depends on the controller's firmware, so always write the command byte during
initialization. Typical values:

| Value | Meaning                                                      |
|-------|--------------------------------------------------------------|
| `$44` | polled, keyboard and mouse on, set 1 scan codes              |
| `$47` | interrupts for keyboard and mouse, set 1 scan codes          |
| `$07` | interrupts for keyboard and mouse, raw set 2 scan codes      |

### 7.5 Interrupts

When bit 0 or bit 1 of the command byte is set, the controller raises the card's keyboard
interrupt each time it puts a byte from that device in the output buffer. Keyboard and mouse share
one IRQ, chosen with jumper J2 ([section 4](#4-interrupts)). The interrupt drops when the host reads
`$1E`.

In the handler, read the status register, then read `$1E`. Status bit 5 tells you whether the byte
is from the mouse. Reading `$1E` clears the interrupt, so the next byte gives a new rising edge.
See [example 11.5](#115-keyboard-and-mouse-interrupt-handler).

### 7.6 Talking to the keyboard

A byte written to `$1E` (without a controller command first) goes to the keyboard. The keyboard
answers each command with `$FA` (acknowledge) or `$FE` (resend).

| Command | Action                                          | Reply                    |
|---------|-------------------------------------------------|--------------------------|
| `$FF`   | Reset and self test                             | `$FA`, then `$AA` = OK   |
| `$ED`   | Set LEDs; then send a byte: bit 0 Scroll Lock, bit 1 Num Lock, bit 2 Caps Lock | `$FA` after each byte |
| `$F0`   | Scan code set; then send 1, 2 or 3 (0 = ask)    | `$FA` after each byte    |
| `$F3`   | Typematic rate and delay; then send the value   | `$FA` after each byte    |
| `$F4`   | Enable scanning                                 | `$FA`                    |
| `$F5`   | Disable scanning                                | `$FA`                    |

Keyboards send scan code set 2. With command byte bit 6 set, the controller turns it into set 1:
one byte per key press, with bit 7 set on release. With bit 6 clear, you get set 2: a key release
is `$F0` followed by the key code.

### 7.7 Talking to the mouse

Every byte for the mouse must be preceded by command `$D4` written to `$1F`. The mouse answers
each command with `$FA`. Its replies come back through `$1E` with status bit 5 set.

| Command | Action                                     | Reply                         |
|---------|--------------------------------------------|-------------------------------|
| `$FF`   | Reset and self test                        | `$FA`, `$AA`, then ID `$00`   |
| `$F6`   | Set defaults                               | `$FA`                         |
| `$F3`   | Sample rate; then send rate (via `$D4`)    | `$FA` after each byte         |
| `$F4`   | Enable data reporting                      | `$FA`                         |
| `$F5`   | Disable data reporting                     | `$FA`                         |

Once reporting is on, the mouse sends a 3-byte packet for each movement or button change:

| Byte | Bits                                                                         |
|------|------------------------------------------------------------------------------|
| 0    | bit 0 left, bit 1 right, bit 2 middle, bit 3 always 1, bit 4 X sign, bit 5 Y sign, bit 6 X overflow, bit 7 Y overflow |
| 1    | X movement, low 8 bits (positive = right)                                    |
| 2    | Y movement, low 8 bits (positive = **up**)                                   |

X and Y are 9-bit two's complement numbers: the sign bit from byte 0 and the low 8 bits from
byte 1 or 2. Use bit 3 of byte 0 to find the start of a packet if you lose track.

## 8. IEC serial port

The IEC port connects Commodore serial bus devices: 1541 and 1571 drives, printers and similar.
The card provides the electrical interface only. Software runs the bus protocol by setting and
reading the lines.

### 8.1 Registers

All three lines are open collector with 1k pull-ups. Each line is **high when released** and **low
when pulled**. On the IEC bus, low means "true".

**Write `$00`:**

| Bit | Line | Write 1 means          |
|-----|------|------------------------|
| 0   | ATN  | pull ATN low (assert)  |
| 1   | CLK  | pull CLK low           |
| 2   | DATA | pull DATA low          |
| 3-7 | -    | ignored, write 0       |

**Read `$00`:**

| Bit | Line | Reads                                |
|-----|------|--------------------------------------|
| 0   | CLK  | 1 = high (released), 0 = low         |
| 1   | DATA | 1 = high (released), 0 = low         |
| 2-7 | -    | undefined, mask them off             |

**The bit positions differ between read and write.** CLK is bit 1 when writing and bit 0 when
reading. DATA is bit 2 when writing and bit 1 when reading.

Reads show the line itself, so they include the card's own output: while the card pulls DATA low,
DATA reads 0 whatever the other devices do. ATN can't be read back, and the output latch can't be
read either. Keep a copy of the last value written.

### 8.2 Connector

J7 is a standard 6-pin DIN IEC connector.

| Pin | Signal            |
|-----|-------------------|
| 1   | SRQ (not connected) |
| 2   | GND               |
| 3   | ATN               |
| 4   | CLK               |
| 5   | DATA              |
| 6   | RESET (not connected) |

The card can't reset the drives, and fast serial (SRQ, 1571 burst mode) isn't available.

### 8.3 The protocol

The card is always the bus controller: it is the only device that pulls ATN. This summary covers
the standard Commodore serial protocol, which all IEC devices understand.

**Sending a byte** (the card is the talker):

1. Release CLK: "ready to send". Wait until DATA goes high: all listeners are ready. This can take
   a long time if a drive is busy.
2. Within 200 us, pull CLK low. (If this is the last byte, signal EOI instead: keep CLK released and
   wait for the listener to pull DATA low for about 60 us and release it, then pull CLK low.)
3. For each bit, least significant first: set DATA (released = 1, pulled = 0), wait about 60 us,
   release CLK for about 60 us (the listener reads the bit now), then pull CLK low and release
   DATA.
4. With CLK still low, wait up to 1 ms for the listener to pull DATA low: "byte received". If it
   doesn't, no device is listening.

**Receiving a byte** (the card is the listener, holding DATA low):

1. Wait until the talker releases CLK: "ready to send".
2. Release DATA: "ready for data".
3. Wait for CLK to go low. If it stays high for more than 200 us, the talker is signalling EOI: pull
   DATA low for about 60 us, release it, then keep waiting for CLK low.
4. For each bit, least significant first: wait for CLK high, read DATA (high = 1), wait for CLK low.
5. Pull DATA low: "byte received".

The talker sets the bit timing when the card receives, and a drive releases CLK for only about
20 us per bit. Poll the port in a tight loop and keep interrupts off while a byte is moving.

**Commands under ATN.** To address a device, pull ATN and CLK low and release DATA. Every device
on the bus pulls DATA low within 1 ms; if DATA stays high, no device is present. Then send the
command bytes as above, with ATN held low.

| Byte          | Command                                                    |
|---------------|------------------------------------------------------------|
| `$20` + dev   | LISTEN: device `dev` (4-30) is to receive                  |
| `$3F`         | UNLISTEN: all listeners stop                               |
| `$40` + dev   | TALK: device `dev` is to send                              |
| `$5F`         | UNTALK: the talker stops                                   |
| `$60` + sa    | Secondary address `sa` (0-15): data channel                |
| `$E0` + sa    | CLOSE channel `sa`                                         |
| `$F0` + sa    | OPEN channel `sa`; the file name follows as data           |

After LISTEN and a secondary address, release ATN (keeping CLK low) and send the data bytes. Send
the last one with EOI, then send UNLISTEN.

After TALK and a secondary address, **turn the bus around**: pull DATA low, then release ATN and
CLK. The device pulls CLK low to show it is now the talker. Receive bytes until one comes with EOI,
then send UNTALK.

See [example 11.6](#116-iec-bus) for the routines and a complete example that reads a drive's
status channel.

## 9. Activity and status LEDs

| LED | Label     | Lit when                                                  |
|-----|-----------|-----------------------------------------------------------|
| D1  | KM        | the host accesses the keyboard controller (`$1E`, `$1F`)  |
| D4  | PAR       | the host accesses the parallel port (`$10`-`$13`)         |
| D6  | IEC       | the host accesses the IEC port (`$00`-`$0F`)              |
| D2  | STATUS0   | parallel control bit 6 = 1                                |
| D3  | STATUS1   | parallel control bit 7 = 1                                |
| D5  | INT       | the IRQ line jumpered on J5 is low                        |

The access LEDs light only for the length of the I/O cycle, so they flicker with activity rather
than staying on. D2 and D3 are under software control and make handy status lights.

## 10. Known limitations and quirks

* **Non-standard addresses.** The card's 32 byte block can't place the parallel port at `378`/`278`
  or the keyboard controller at `60`/`64`. BIOS and DOS printer and keyboard support won't see it.
* **Latches not reset.** The parallel and IEC outputs are random until written
  ([section 5](#5-power-on-state)).
* **No parallel port interrupt** on v1.1 ([section 4](#4-interrupts)). Poll the status register.
* **One IRQ for keyboard and mouse**, and it can't be shared with other cards.
* **AEN isn't decoded.** During an ISA DMA cycle, an I/O read or write whose address matches the
  card's block can select it. This only matters on hosts that use ISA DMA.
* **Keyboard controller output port.** Don't write it (command `$D1`) or pulse it (`$F0`-`$FF`).
* **IEC read and write bits are in different positions**, and ATN can't be read back
  ([section 8.1](#81-registers)).
* **No IEC SRQ or RESET.** No fast serial, and drives can't be reset from the host.

## 11. Programming examples

These examples use C with `inp()` and `outp()`, as on a real-mode x86 host. `delay_us()`,
`disable()` and `enable()` stand for your own microsecond delay and interrupt disable/enable
routines. Adapt the base address and port functions to your system.

```c
#define MIO_BASE   0x300

#define IEC_PORT   (MIO_BASE + 0x00)
#define LPT_DATA   (MIO_BASE + 0x10)
#define LPT_STAT   (MIO_BASE + 0x11)
#define LPT_CTRL   (MIO_BASE + 0x12)
#define KBC_DATA   (MIO_BASE + 0x1E)
#define KBC_STAT   (MIO_BASE + 0x1F)
#define KBC_CMD    (MIO_BASE + 0x1F)
```

### 11.1 Parallel port initialization

```c
/* Control bits */
#define LPT_STROBE   0x01
#define LPT_AUTOFD   0x02
#define LPT_INIT     0x04     /* 1 = released, 0 = reset printer */
#define LPT_SELIN    0x08
#define LPT_INPUT    0x20     /* data outputs off, read the other end */
#define LPT_STATUS0  0x40
#define LPT_STATUS1  0x80

/* Status bits */
#define LPT_NOTBUSY  0x80
#define LPT_NACK     0x40
#define LPT_PAPEROUT 0x20
#define LPT_SELECT   0x10
#define LPT_NERROR   0x08

static unsigned char lpt_ctrl;            /* copy of the control latch */

static void lpt_set_ctrl(unsigned char v)
{
    lpt_ctrl = v;
    outp(LPT_CTRL, v);
}

void mio_init(void)
{
    outp(IEC_PORT, 0x00);                 /* release the IEC bus first */
    outp(LPT_DATA, 0x00);
    lpt_set_ctrl(LPT_SELIN);              /* INIT low: reset the printer */
    delay_us(100);
    lpt_set_ctrl(LPT_SELIN | LPT_INIT);   /* $0C: ready */
}

/* 1 if the parallel port is there: the data lines read back what was written */
int lpt_present(void)
{
    outp(LPT_DATA, 0x55);
    if (inp(LPT_DATA) != 0x55) return 0;
    outp(LPT_DATA, 0xAA);
    if (inp(LPT_DATA) != 0xAA) return 0;
    outp(LPT_DATA, 0x00);
    return 1;
}
```

### 11.2 Printing

```c
/* Returns 0 when the byte is sent, -1 if the printer stays busy or reports an error */
int lpt_putc(unsigned char c)
{
    unsigned long n = 1000000UL;

    while (!(inp(LPT_STAT) & LPT_NOTBUSY)) {
        if (!(inp(LPT_STAT) & LPT_NERROR) || --n == 0)
            return -1;
    }
    outp(LPT_DATA, c);
    delay_us(1);                                  /* data setup */
    outp(LPT_CTRL, lpt_ctrl | LPT_STROBE);        /* strobe on */
    delay_us(1);
    outp(LPT_CTRL, lpt_ctrl);                     /* strobe off */
    return 0;
}

void lpt_puts(const char *s)
{
    while (*s)
        if (lpt_putc((unsigned char)*s++) < 0)
            break;
}
```

### 11.3 Status lights

```c
void status_leds(int led0, int led1)
{
    unsigned char v = lpt_ctrl & ~(LPT_STATUS0 | LPT_STATUS1);
    if (led0) v |= LPT_STATUS0;
    if (led1) v |= LPT_STATUS1;
    lpt_set_ctrl(v);
}
```

### 11.4 Keyboard and mouse initialization

```c
#define KBC_OBF   0x01
#define KBC_IBF   0x02
#define KBC_AUXB  0x20

#define KBC_TIMEOUT  100000UL

static int kbc_write_ready(void)
{
    unsigned long n = KBC_TIMEOUT;
    while (inp(KBC_STAT) & KBC_IBF)
        if (--n == 0) return -1;
    return 0;
}

static int kbc_cmd(unsigned char c)
{
    if (kbc_write_ready() < 0) return -1;
    outp(KBC_CMD, c);
    return 0;
}

static int kbc_write(unsigned char d)
{
    if (kbc_write_ready() < 0) return -1;
    outp(KBC_DATA, d);
    return 0;
}

/* Next byte from the controller, keyboard or mouse, or -1 on timeout */
static int kbc_read(void)
{
    unsigned long n = KBC_TIMEOUT;
    while (!(inp(KBC_STAT) & KBC_OBF))
        if (--n == 0) return -1;
    return inp(KBC_DATA);
}

static void kbc_flush(void)
{
    while (inp(KBC_STAT) & KBC_OBF)
        (void)inp(KBC_DATA);
}

/* Send a byte to the mouse and wait for its acknowledge */
static int mouse_write(unsigned char d)
{
    if (kbc_cmd(0xD4) < 0 || kbc_write(d) < 0) return -1;
    return (kbc_read() == 0xFA) ? 0 : -1;
}

/* Returns a bit mask: bit 0 = keyboard found, bit 1 = mouse found. -1 if the controller fails. */
int kbc_init(unsigned char command_byte)
{
    int found = 0;

    kbc_cmd(0xAD);                        /* keyboard port off */
    kbc_cmd(0xA7);                        /* mouse port off */
    kbc_flush();

    if (kbc_cmd(0xAA) < 0 || kbc_read() != 0x55)
        return -1;                        /* controller self test failed */

    /* Polled while setting up, ports enabled, set 1 scan codes */
    kbc_cmd(0x60);
    kbc_write(0x44);

    kbc_cmd(0xAE);                        /* keyboard port on */
    kbc_cmd(0xA8);                        /* mouse port on */

    /* Keyboard reset: $FA, then $AA */
    if (kbc_write(0xFF) == 0 && kbc_read() == 0xFA && kbc_read() == 0xAA)
        found |= 1;

    /* Mouse reset: $FA, $AA, $00. Then turn on data reporting. */
    if (mouse_write(0xFF) == 0 && kbc_read() == 0xAA && kbc_read() == 0x00 &&
        mouse_write(0xF4) == 0)
        found |= 2;

    kbc_flush();
    kbc_cmd(0x60);
    kbc_write(command_byte);              /* e.g. $47 for interrupts, $44 for polled */
    return found;
}

/* Keyboard LEDs: bit 0 Scroll Lock, bit 1 Num Lock, bit 2 Caps Lock */
void kbd_leds(unsigned char leds)
{
    kbc_write(0xED);
    kbc_read();                           /* $FA */
    kbc_write(leds);
    kbc_read();                           /* $FA */
}
```

A keyboard reset can take up to about half a second. If `KBC_TIMEOUT` is too short on a fast host,
increase it or base it on a timer.

### 11.5 Keyboard and mouse interrupt handler

```c
volatile unsigned char key_buf[32];
volatile unsigned char key_head;          /* written by the handler */

volatile unsigned char mouse_pkt[3];
volatile unsigned char mouse_pos;
volatile int mouse_dx, mouse_dy, mouse_buttons;

static void mouse_byte(unsigned char b)
{
    if (mouse_pos == 0 && !(b & 0x08))
        return;                           /* not a packet start: resynchronize */
    mouse_pkt[mouse_pos++] = b;
    if (mouse_pos == 3) {
        int dx = mouse_pkt[1], dy = mouse_pkt[2];
        if (mouse_pkt[0] & 0x10) dx -= 256;
        if (mouse_pkt[0] & 0x20) dy -= 256;
        mouse_dx += dx;
        mouse_dy -= dy;                   /* mouse Y is positive up; make it screen down */
        mouse_buttons = mouse_pkt[0] & 0x07;
        mouse_pos = 0;
    }
}

/* Called from the IRQ chosen with J2 */
void kbc_isr(void)
{
    unsigned char st;

    while ((st = (unsigned char)inp(KBC_STAT)) & KBC_OBF) {
        unsigned char b = (unsigned char)inp(KBC_DATA);
        if (st & KBC_AUXB)
            mouse_byte(b);
        else
            key_buf[key_head++ & 31] = b;
    }
    /* acknowledge the interrupt controller here */
}
```

### 11.6 IEC bus

```c
/* Write bits */
#define IEC_ATN       0x01
#define IEC_CLK       0x02
#define IEC_DATA      0x04
/* Read bits */
#define IEC_CLK_IN    0x01
#define IEC_DATA_IN   0x02

#define IEC_READY_US  5000000UL           /* a busy drive can take seconds */

static unsigned char iec_out;             /* copy of the output latch */

static void iec_pull(unsigned char bits)    { iec_out |= bits;  outp(IEC_PORT, iec_out); }
static void iec_release(unsigned char bits) { iec_out &= ~bits; outp(IEC_PORT, iec_out); }

/* Wait until (port & mask) == want. 1 if it happened, 0 after about us microseconds. */
static int iec_wait(unsigned char mask, unsigned char want, unsigned long us)
{
    for (;;) {
        if ((inp(IEC_PORT) & mask) == want)
            return 1;
        if (us < 10)
            return 0;
        delay_us(10);
        us -= 10;
    }
}

/* Send one byte. eoi = 1 for the last byte. 0 = OK, -1 = no listener. */
int iec_send(unsigned char b, int eoi)
{
    int i;

    delay_us(100);                                    /* time between bytes */
    iec_release(IEC_CLK);                             /* ready to send */
    if (!iec_wait(IEC_DATA_IN, IEC_DATA_IN, IEC_READY_US))
        return -1;                                    /* listeners ready */

    if (eoi) {                                        /* listener acknowledges EOI */
        if (!iec_wait(IEC_DATA_IN, 0, 1000)) return -1;
        if (!iec_wait(IEC_DATA_IN, IEC_DATA_IN, 1000)) return -1;
    }

    disable();
    iec_pull(IEC_CLK);
    for (i = 0; i < 8; i++) {
        if (b & 1) iec_release(IEC_DATA); else iec_pull(IEC_DATA);
        delay_us(60);
        iec_release(IEC_CLK);                         /* bit valid */
        delay_us(60);
        iec_pull(IEC_CLK);
        iec_release(IEC_DATA);
        b >>= 1;
    }
    enable();

    return iec_wait(IEC_DATA_IN, 0, 1000) ? 0 : -1;   /* byte received */
}

/* Receive one byte. Sets *eoi on the last byte. Returns the byte, or -1 on timeout. */
int iec_receive(int *eoi)
{
    unsigned char b = 0, v;
    unsigned n;
    int i;

    *eoi = 0;
    if (!iec_wait(IEC_CLK_IN, IEC_CLK_IN, IEC_READY_US))
        return -1;                                    /* talker ready to send */
    iec_release(IEC_DATA);                            /* ready for data */

    if (!iec_wait(IEC_CLK_IN, 0, 200)) {              /* no start within 200 us: EOI */
        *eoi = 1;
        iec_pull(IEC_DATA);
        delay_us(60);
        iec_release(IEC_DATA);
        if (!iec_wait(IEC_CLK_IN, 0, 1000)) return -1;
    }

    disable();
    for (i = 0; i < 8; i++) {
        n = 0;                                        /* wait for CLK high, bit valid */
        while (!((v = (unsigned char)inp(IEC_PORT)) & IEC_CLK_IN))
            if (++n == 0) { enable(); return -1; }
        b = (unsigned char)((b >> 1) | ((v & IEC_DATA_IN) ? 0x80 : 0));
        n = 0;                                        /* wait for CLK low */
        while (inp(IEC_PORT) & IEC_CLK_IN)
            if (++n == 0) { enable(); return -1; }
    }
    enable();

    iec_pull(IEC_DATA);                               /* byte received */
    return b;
}

/* Send a command byte under ATN. 0 = OK, -1 = no device. */
int iec_atn(unsigned char cmd)
{
    iec_pull(IEC_ATN | IEC_CLK);
    iec_release(IEC_DATA);
    if (!iec_wait(IEC_DATA_IN, 0, 1000))              /* devices answer ATN */
        goto fail;
    if (iec_send(cmd, 0) < 0)
        goto fail;
    return 0;
fail:
    iec_release(IEC_ATN | IEC_CLK);
    return -1;
}

void iec_atn_end(void)                                /* after LISTEN: keep talking */
{
    iec_release(IEC_ATN);
    delay_us(20);
}

void iec_turnaround(void)                             /* after TALK: become the listener */
{
    iec_pull(IEC_DATA);
    iec_release(IEC_ATN | IEC_CLK);
    iec_wait(IEC_CLK_IN, 0, 1000);                    /* the device takes CLK */
}
```

**Example: read a drive's status.** Channel 15 of a drive returns its status message, such as
`00, OK,00,00`, and can be read without opening it.

```c
/* Read the status of drive dev (usually 8) into buf. Returns the length, or -1. */
int iec_drive_status(unsigned char dev, char *buf, int size)
{
    int len = 0, eoi = 0, c;

    if (iec_atn(0x40 + dev) < 0)                      /* TALK */
        return -1;
    if (iec_send(0x60 + 15, 0) < 0)                   /* secondary address 15 */
        return -1;
    iec_turnaround();

    while (!eoi) {
        if ((c = iec_receive(&eoi)) < 0)
            break;
        if (len < size - 1)
            buf[len++] = (char)c;
    }
    buf[len] = '\0';

    iec_atn(0x5F);                                    /* UNTALK */
    iec_release(IEC_ATN | IEC_CLK | IEC_DATA);
    return len;
}

/* Send a DOS command such as "I0" or "S0:OLDFILE" to drive dev */
int iec_drive_command(unsigned char dev, const char *cmd)
{
    if (iec_atn(0x20 + dev) < 0)                      /* LISTEN */
        return -1;
    if (iec_send(0x60 + 15, 0) < 0)                   /* secondary address 15 */
        return -1;
    iec_atn_end();

    while (*cmd) {
        int last = (cmd[1] == '\0');
        if (iec_send((unsigned char)*cmd++, last) < 0)
            return -1;
    }

    iec_atn(0x3F);                                    /* UNLISTEN */
    iec_release(IEC_ATN | IEC_CLK | IEC_DATA);
    return 0;
}
```

To load a file, send LISTEN, `$F0` + channel with the file name, UNLISTEN; then TALK, `$60` +
channel and receive until EOI; then UNTALK; finally LISTEN, `$E0` + channel, UNLISTEN to close it.
Channel 0 is the drive's load channel and channel 1 its save channel.
