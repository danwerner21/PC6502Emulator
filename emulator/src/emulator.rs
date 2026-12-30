use crate::bus::Bus;
use crate::config::{Config, RomBank};
use crate::cpu::Cpu;
use crate::disk::DiskImage;
use crate::rom::Rom;
use crate::video_server::{HostInput, SharedAudio, SharedVideo};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// Console byte that quits the emulator: Ctrl-] (as in telnet). Ctrl-C and
/// Ctrl-D are delivered to the guest -- DOS/65 uses them.
pub const EXIT_KEY: u8 = 0x1D;

/// Top-level machine: owns the CPU, bus, and all peripherals.
pub struct Machine {
    pub cpu: Cpu,
    pub bus: Bus,
    /// When true, `run()` prints a one-line CPU status to stderr every 1000 cycles.
    pub debug: bool,
    /// Emulated clock rate the run loop paces to; 0 = as fast as possible.
    pub cpu_hz: u64,
    diag: StartupDiag,
}

/// How the machine ended up configured, captured in `new()` for the startup
/// diagnostics `run()` prints — `Config` itself is consumed before `run()`.
struct StartupDiag {
    config_path: Option<String>,
    rom_hex_path: Option<String>,
    rom_loaded: bool,
    rom_bank: RomBank,
    disk_path: Option<String>,
    disk_sectors: Option<u32>,
    /// The configured disk path, set only when `DiskImage::load()` failed for it.
    disk_error: Option<String>,
    disk_write_back: bool,
    /// Outcome of installing `Config::boot_image`, when one is set.
    boot_image_note: Option<String>,
}

fn rom_bank_str(bank: &RomBank) -> &'static str {
    match bank {
        RomBank::Base => "base",
        RomBank::Video => "video",
    }
}

/// Render the last ACIA byte emitted for the `--debug` heartbeat line.
fn format_last_acia(byte: Option<u8>) -> String {
    match byte {
        None => "-".to_string(),
        Some(b) if (0x20..=0x7E).contains(&b) => (b as char).to_string(),
        Some(b) => format!("\\x{:02X}", b),
    }
}

/// Holds the terminal in raw mode; restores it when dropped, including during
/// panic unwinding, so a crash never leaves the user's shell in raw mode.
struct RawModeGuard {
    /// Console input mode from before raw mode, if Windows key translation
    /// was turned on (see `win_console`).
    #[cfg(windows)]
    saved_mode: Option<u32>,
}

impl RawModeGuard {
    /// Enter raw mode. Returns None if stdin isn't a real terminal.
    fn enable() -> Option<Self> {
        #[cfg(windows)]
        let original = win_console::input_mode();
        crossterm::terminal::enable_raw_mode().ok()?;
        Some(RawModeGuard {
            #[cfg(windows)]
            saved_mode: original.filter(|_| win_console::enable_vt_input()),
        })
    }

    /// True when the Windows console is translating keys to VT sequences.
    fn windows_vt_input(&self) -> bool {
        #[cfg(windows)]
        return self.saved_mode.is_some();
        #[cfg(not(windows))]
        return false;
    }
}

impl Drop for RawModeGuard {
    fn drop(&mut self) {
        let _ = crossterm::terminal::disable_raw_mode();
        // disable_raw_mode only turns line input, echo and Ctrl-C handling
        // back on; put back the exact mode the shell had.
        #[cfg(windows)]
        if let Some(mode) = self.saved_mode {
            win_console::set_input_mode(mode);
        }
    }
}

/// Windows drops function, arrow and editing keys from byte reads unless the
/// program asks for them as the VT escape sequences other terminals send.
#[cfg(windows)]
mod win_console {
    use crossterm_winapi::{ConsoleMode, Handle};

    const ENABLE_VIRTUAL_TERMINAL_INPUT: u32 = 0x0200;

    fn console() -> Option<ConsoleMode> {
        Handle::current_in_handle().ok().map(ConsoleMode::from)
    }

    pub fn input_mode() -> Option<u32> {
        console()?.mode().ok()
    }

    pub fn set_input_mode(mode: u32) -> bool {
        console().is_some_and(|c| c.set_mode(mode).is_ok())
    }

    /// Returns false on consoles without VT input (before Windows 10), which
    /// keep working without the special keys.
    pub fn enable_vt_input() -> bool {
        input_mode().is_some_and(|mode| set_input_mode(mode | ENABLE_VIRTUAL_TERMINAL_INPUT))
    }
}

/// Map a terminal byte to what the guest should receive. With VT input on,
/// the Windows console sends DEL (7F) for Backspace instead of BS (08); turn
/// it back into BS, since DOS/65 programs may treat DEL as "delete under the
/// cursor". The Delete key is unaffected: it arrives as `ESC [3~`.
fn translate_key(byte: u8, windows_vt_input: bool) -> u8 {
    match byte {
        0x7F if windows_vt_input => 0x08,
        b => b,
    }
}

/// Spawn a background thread that reads stdin byte-by-byte and forwards each
/// byte over the returned channel. Used by `run()` to feed keystrokes into
/// ACIA RX without blocking the CPU loop on stdin I/O.
fn spawn_stdin_reader() -> mpsc::Receiver<u8> {
    let (tx, rx) = mpsc::channel::<u8>();
    thread::spawn(move || {
        use std::io::Read;
        let mut stdin = std::io::stdin();
        let mut byte = [0u8; 1];
        loop {
            match stdin.read(&mut byte) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if tx.send(byte[0]).is_err() {
                        break;
                    }
                }
            }
        }
    });
    rx
}

impl Machine {
    pub fn new(cfg: Config) -> Self {
        let rom_hex_path = cfg.rom_hex.clone();
        let rom_load_result = cfg
            .rom_hex
            .as_ref()
            .map(|path| Rom::load_hex(path, cfg.rom_bank.clone()));
        let rom_loaded = matches!(rom_load_result, Some(Ok(_)));
        let rom = match rom_load_result {
            Some(Ok(r)) => r,
            _ => Rom::blank(cfg.rom_bank.clone()),
        };

        let disk_path = cfg.disk_image.clone();
        let mut boot_image_note: Option<String> = None;
        let disk_result = cfg
            .disk_image
            .as_ref()
            .map(|p| DiskImage::load(p).map(|d| (p.clone(), d)));
        let (disk, disk_sectors, disk_error) = match disk_result {
            Some(Ok((_, mut d))) => {
                d.set_write_back(cfg.disk_write_back);
                if let Some(path) = &cfg.boot_image {
                    boot_image_note = Some(match std::fs::read_to_string(path) {
                        Ok(text) => match d.install_boot_image(&text) {
                            Ok(n) => format!("{path} ({n} bytes into LBA 0-59, in memory only, as WBOOT would)"),
                            Err(e) => format!("ERROR — {path}: {e} (booting what is on the disk)"),
                        },
                        Err(e) => format!("ERROR — cannot read {path}: {e} (booting what is on the disk)"),
                    });
                }
                let sectors = d.sector_count();
                (Some(d), Some(sectors), None)
            }
            Some(Err(_)) => (None, None, cfg.disk_image.clone()),
            None => (None, None, None),
        };

        let diag = StartupDiag {
            config_path: cfg.config_path.clone(),
            rom_hex_path,
            rom_loaded,
            rom_bank: cfg.rom_bank.clone(),
            disk_path,
            disk_sectors,
            disk_error,
            disk_write_back: cfg.disk_write_back,
            boot_image_note,
        };

        let bus = Bus::new(&cfg, rom, disk);
        let cpu = Cpu::new();
        Machine { cpu, bus, debug: false, cpu_hz: cfg.cpu_hz, diag }
    }

    /// Construct directly from a CPU and bus, bypassing config-based ROM/disk
    /// loading. For tests that build a synthetic ROM or bus in-memory rather
    /// than loading one from a file; startup diagnostics report empty/blank
    /// for a machine built this way.
    pub fn from_parts(cpu: Cpu, bus: Bus) -> Self {
        Machine {
            cpu,
            bus,
            debug: false,
            cpu_hz: 0,
            diag: StartupDiag {
                config_path: None,
                rom_hex_path: None,
                rom_loaded: false,
                rom_bank: RomBank::Base,
                disk_path: None,
                disk_sectors: None,
                disk_error: None,
                disk_write_back: false,
                boot_image_note: None,
            },
        }
    }

    /// Execute one instruction, or enter the IRQ handler first when the bus
    /// IRQ line is asserted and unmasked.  Returns cycles consumed.
    pub fn step_one(&mut self) -> u32 {
        let irq = self.bus.irq_line();
        // Safety: read and write callbacks are called sequentially by the CPU,
        // never concurrently, so aliasing the bus pointer is sound.
        let bus: *mut Bus = &mut self.bus;
        let cpu = &mut self.cpu;
        let mut cycles = 0;
        if irq {
            cycles = cpu.irq(
                |addr| unsafe { (*bus).read(addr) },
                |addr, val| unsafe { (*bus).write(addr, val) },
            );
        }
        if cycles == 0 {
            cycles = cpu.step(
                |addr| unsafe { (*bus).read(addr) },
                |addr, val| unsafe { (*bus).write(addr, val) },
            );
        }
        self.bus.clock += cycles as u64;
        cycles
    }

    /// Print config/ROM/disk/reset-vector diagnostics to stderr. Always runs
    /// (independent of `--debug`) so a blank ROM or missing disk is visible
    /// immediately instead of looking like a silent hang.
    fn print_startup_diagnostics(&self) {
        eprintln!(
            "Config: {}",
            self.diag.config_path.as_deref().unwrap_or("compiled defaults")
        );
        match (self.diag.rom_hex_path.as_deref(), self.diag.rom_loaded) {
            (Some(path), true) => eprintln!(
                "ROM: {} (bank: {})",
                path,
                rom_bank_str(&self.diag.rom_bank)
            ),
            (Some(path), false) => eprintln!(
                "ROM: WARNING — configured as \"{}\" but could not open (using blank $FF-filled ROM)",
                path
            ),
            (None, _) => {
                eprintln!("ROM: blank ($FF-filled) — set PC6502_ROM_HEX or rom_hex in config")
            }
        }
        match (self.diag.disk_path.as_deref(), self.diag.disk_sectors) {
            (Some(path), Some(sectors)) => eprintln!(
                "Disk: {} ({} sectors, {})",
                path,
                sectors,
                if self.diag.disk_write_back {
                    "writes saved to the file"
                } else {
                    "writes kept in memory only"
                }
            ),
            (Some(_), None) => {
                let path = self.diag.disk_error.as_deref().unwrap_or("<unknown>");
                let cwd = std::env::current_dir()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|_| "<unknown>".to_string());
                eprintln!(
                    "Disk: ERROR — configured as \"{}\" but could not open (check path is relative to cwd: {})",
                    path, cwd
                );
            }
            (None, _) => eprintln!("Disk: none — XT-IDE returns zeros"),
        }
        if let Some(note) = &self.diag.boot_image_note {
            eprintln!("Boot image: {note}");
        }
        eprintln!("Reset vector: ${:04X}", self.cpu.pc);
    }

    /// Run with RESET: this terminal is the serial console (stdin -> ACIA
    /// RX, ACIA TX -> stdout). Ctrl-] quits.
    pub fn run(&mut self) {
        self.run_loop(None, None);
    }

    /// Like `run()`, plus the browser session: publishes the video card
    /// into `shared` and the sound card's audio into `audio` for the video
    /// server, and feeds browser input (`input`) to the Multi-I/O card's PS/2
    /// ports and the sound card's joystick ports. The serial
    /// console is unchanged -- DOS/65 and the monitor stay on the ACIA; the
    /// video card and its keyboard are a separate path.
    pub fn run_with_video(&mut self, shared: SharedVideo, audio: SharedAudio, input: mpsc::Receiver<HostInput>) {
        self.run_loop(Some((shared, audio)), Some(input));
    }

    fn run_loop(&mut self, session: Option<(SharedVideo, SharedAudio)>, input: Option<mpsc::Receiver<HostInput>>) {
        {
            let bus = &mut self.bus;
            self.cpu.reset(|addr| bus.read(addr));
        }
        self.print_startup_diagnostics();
        match self.cpu_hz {
            0 => eprintln!("Clock: unthrottled (sound and frames assume 2 MHz)"),
            hz => eprintln!("Clock: {}.{:03} MHz", hz / 1_000_000, (hz % 1_000_000) / 1000),
        }
        eprintln!("Console: this terminal is the PC6502 serial console. Press Ctrl-] to quit.");

        // Raw mode delivers each keypress as soon as it's typed, without
        // waiting for Enter, and turns off the terminal's own signal keys,
        // so Ctrl-C reaches the guest as a plain byte. If stdin isn't a real
        // TTY (e.g. piped input) this fails and we fall back to plain reads.
        let raw_mode_guard = RawModeGuard::enable();
        let windows_vt_input = raw_mode_guard.as_ref().is_some_and(RawModeGuard::windows_vt_input);

        let stdin_rx = spawn_stdin_reader();

        // PC6502_KBD_TRACE=1: print each scancode byte drained from the
        // browser session, for verifying the browser->WS->channel->
        // controller relay live. Separate from --debug because the heartbeat
        // there prints every 1000 cycles -- far too noisy to spot keystrokes.
        let kbd_trace = std::env::var_os("PC6502_KBD_TRACE").is_some();

        // Emulation runs in slices of about 1 ms of emulated time. Between
        // slices the loop moves console and browser I/O and then sleeps
        // until wall-clock time catches up with emulated time, so the guest
        // runs at the real machine's speed (delay loops, game timing) and
        // the I/O threads always get CPU time. Unthrottled (cpu_hz = 0), it
        // yields once per slice instead.
        let hz = self.cpu_hz;
        let slice_cycles: u64 = if hz > 0 { (hz / 1000).max(100) } else { 20_000 };
        // The video card's frames are 60 Hz of emulated time.
        let frame_base_hz: u64 = if hz > 0 { hz } else { 2_000_000 };
        let frame_cycles: u64 = (frame_base_hz / 60).max(1);
        const MIN_PUBLISH_INTERVAL: Duration = Duration::from_millis(10);
        const MAX_LAG: Duration = Duration::from_millis(200);

        let mut total: u64 = 0;
        let mut next_frame_at = frame_cycles;
        let mut next_debug_at: u64 = 1000;
        let mut last_acia_byte: Option<u8> = None;
        let mut published_gen: Option<u64> = None;
        let mut last_publish = Instant::now();
        let mut pace_origin = Instant::now();
        let mut pace_cycles: u64 = 0;
        let mut audio_buf: Vec<i16> = Vec::new();
        // 20 ms of interleaved stereo.
        const AUDIO_CHUNK: usize = (crate::sound::SAMPLE_RATE as usize / 50) * 2;

        loop {
            let slice_end = total + slice_cycles;
            while total < slice_end {
                total += self.step_one() as u64;
                if total >= next_frame_at {
                    next_frame_at += frame_cycles;
                    // Frame start: the card latches its sprite table; the
                    // snapshot taken here is the state the frame shows.
                    self.bus.video_mut().start_frame();
                    if let Some((shared, _)) = &session {
                        let gen = self.bus.video().generation();
                        if published_gen != Some(gen) && last_publish.elapsed() >= MIN_PUBLISH_INTERVAL {
                            *shared.lock().unwrap() = self.bus.video().clone();
                            published_gen = Some(gen);
                            last_publish = Instant::now();
                        }
                    }
                }
            }

            // Sound card audio -> browser, in chunks of about 20 ms.
            let samples = self.bus.take_audio();
            if let Some((_, audio)) = &session {
                audio_buf.extend_from_slice(&samples);
                if audio_buf.len() >= AUDIO_CHUNK {
                    audio.lock().unwrap().push(&audio_buf);
                    audio_buf.clear();
                }
            }

            // Serial output -> terminal.
            let out = self.bus.acia_mut().drain_output();
            if !out.is_empty() {
                use std::io::Write;
                let mut stdout = std::io::stdout();
                let _ = stdout.write_all(&out);
                let _ = stdout.flush();
                last_acia_byte = out.last().copied();
            }

            // Terminal keystrokes -> ACIA RX.
            let mut exit_requested = false;
            for b in stdin_rx.try_iter() {
                if b == EXIT_KEY {
                    exit_requested = true;
                    break;
                }
                self.bus.acia_mut().inject_rx(translate_key(b, windows_vt_input));
            }
            if exit_requested {
                eprint!("\r\n[PC6502 emulator: exit]\r\n");
                break;
            }

            // Browser keyboard and mouse -> Multi-I/O PS/2 ports.
            if let Some(rx) = &input {
                for ev in rx.try_iter() {
                    match ev {
                        HostInput::Key(byte) => {
                            if kbd_trace {
                                // \r\n: the terminal is in raw mode.
                                eprint!("[kbd] scancode {byte:02X} from web session\r\n");
                            }
                            self.bus.push_scancode(byte);
                        }
                        HostInput::Mouse { dx, dy, buttons } => self.bus.push_mouse(dx, dy, buttons),
                        HostInput::Joystick { port, pressed } => self.bus.set_joystick(port, pressed),
                    }
                }
            }

            if self.debug {
                while total >= next_debug_at {
                    eprint!(
                        "[{:>9}] PC={:04X} A={:02X} X={:02X} Y={:02X} SP={:02X}  last_acia='{}'\r\n",
                        next_debug_at,
                        self.cpu.pc,
                        self.cpu.a,
                        self.cpu.x,
                        self.cpu.y,
                        self.cpu.sp,
                        format_last_acia(last_acia_byte)
                    );
                    next_debug_at += 1000;
                }
            }

            if hz > 0 {
                let due = Duration::from_nanos(((total - pace_cycles) as u128 * 1_000_000_000 / hz as u128) as u64);
                let elapsed = pace_origin.elapsed();
                if due > elapsed {
                    thread::sleep(due - elapsed);
                } else if elapsed - due > MAX_LAG {
                    // The host fell behind (stall, debugger, heavy load):
                    // carry on from now instead of racing to catch up.
                    pace_origin = Instant::now();
                    pace_cycles = total;
                }
            } else {
                thread::yield_now();
            }
        }
    }

    /// Run up to `max_cycles` after RESET, returning total cycles executed.
    pub fn run_until_cycles(&mut self, max_cycles: u64) -> u64 {
        {
            let bus = &mut self.bus;
            self.cpu.reset(|addr| bus.read(addr));
        }
        let mut total: u64 = 0;
        while total < max_cycles {
            total += self.step_one() as u64;
        }
        total
    }
}

#[cfg(test)]
mod tests {
    use super::translate_key;

    #[test]
    fn windows_backspace_reaches_guest_as_bs() {
        assert_eq!(translate_key(0x7F, true), 0x08);
        assert_eq!(translate_key(0x7F, false), 0x7F);
        for b in (0..=0xFF).filter(|&b| b != 0x7F) {
            assert_eq!(translate_key(b, true), b);
        }
    }
}
