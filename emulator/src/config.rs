use serde::Deserialize;
use std::path::{Path, PathBuf};

/// Which 6502 CPU variant to emulate (OQ-R0.1).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CpuSubtype {
    Nmos6502,
    Cmos65c02,
}

impl Default for CpuSubtype {
    fn default() -> Self {
        CpuSubtype::Cmos65c02
    }
}

/// Which K1 ROM bank is active at power-on (OQ-R0.4).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RomBank {
    Base,
    Video,
}

impl Default for RomBank {
    fn default() -> Self {
        RomBank::Base
    }
}

/// ACIA hardware variant (OQ-R1.1).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AciaVariant {
    R6551,
    W65c51n,
}

impl Default for AciaVariant {
    fn default() -> Self {
        AciaVariant::R6551
    }
}

/// Open-bus byte policy for unmapped reads (OQ-R0.5).
/// Value is returned for $EFA0–$EFCF, $EFF0–$EFFF, unassigned MMU offsets,
/// and physical pages above $7F that are not I/O or ROM.
#[derive(Debug, Clone, Deserialize)]
pub struct OpenBusPolicy {
    /// The byte value returned for unmapped reads. $EA (NOP) is a reasonable
    /// first choice (R-6); $FF is another common candidate.
    pub value: u8,
}

impl Default for OpenBusPolicy {
    fn default() -> Self {
        OpenBusPolicy { value: 0xEA }
    }
}

/// Fill strategy for MMU map SRAM at power-on (OQ-R0.3).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MmuPowerOnFill {
    Zero,
    Random,
    Fixed(u8),
}

impl Default for MmuPowerOnFill {
    fn default() -> Self {
        MmuPowerOnFill::Random
    }
}

/// RTC time-source policy (OQ for rtc_policy in WI-M6).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RtcPolicy {
    Host,
    Fixed,
    Epoch,
}

impl Default for RtcPolicy {
    fn default() -> Self {
        RtcPolicy::Host
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    /// OQ-R0.1 — CPU part. Informational: the CPU core always implements the
    /// 65C02 (the BIOS uses 65C02-only opcodes such as STZ, BRA, PHX).
    #[serde(default)]
    pub cpu_subtype: CpuSubtype,

    /// OQ-R0.2 — CPU clock in Hz. The interactive run loop paces emulation
    /// to this rate so delay loops, game speed and the video card's 60 Hz
    /// frame timing match the real machine. 0 = run as fast as possible.
    /// The sound card's PSG runs from the same 2 MHz clock on the real
    /// board, so this also sets every pitch and envelope time.
    #[serde(default = "default_cpu_hz")]
    pub cpu_hz: u64,

    /// OQ-R0.3 — MMU map SRAM contents at power-on: zero, random, or fixed(n).
    #[serde(default)]
    pub mmu_power_on_fill: MmuPowerOnFill,

    /// OQ-R1.7 — Task-0 edit-window alias compatibility mode. Some board
    /// revisions duplicate every `$EFD0-$EFDF` edit-window write into task 0
    /// as well as the selected setup task. Off by default (the clean
    /// architectural model); enable only to match an affected board [E5].
    #[serde(default)]
    pub mmu_task0_alias_defect: bool,

    /// OQ-R0.4 — Active K1 ROM bank at power-on: base or video.
    #[serde(default)]
    pub rom_bank: RomBank,

    /// OQ-R0.5 — Open-bus policy for unmapped reads.
    #[serde(default)]
    pub open_bus: OpenBusPolicy,

    /// OQ-R0.6 — Shadow-address strap setting. true = low-page (firmware-compatible default).
    #[serde(default = "default_true")]
    pub shadow_addr_low: bool,

    /// OQ-R0.7 — When true, I/O and ROM decode always takes precedence over MMU
    /// mappings at the corresponding physical pages. Unconfirmed on hardware;
    /// set false to use identity-map-only behavior.
    #[serde(default)]
    pub io_rom_always: bool,

    /// OQ-R1.1 — ACIA variant: r6551 or w65c51n.
    #[serde(default)]
    pub acia_variant: AciaVariant,

    /// OQ-R1.4 — CTS signal default. true = CTS asserted (high), which is
    /// firmware-compatible per board jumper belief. A wrong default deadlocks TX.
    #[serde(default = "default_true")]
    pub acia_cts_default: bool,

    /// G-2 (plan-review gap) — Path to raw flat disk image for XT-IDE.
    #[serde(default)]
    pub disk_image: Option<String>,

    /// Write sectors the guest writes back to `disk_image` as they happen,
    /// as a real CF card keeps them. false = changes live only in memory and
    /// are lost on exit.
    #[serde(default = "default_true")]
    pub disk_write_back: bool,

    /// Whether CPU writes to on-board RAM also appear on the ISA bus as
    /// memory writes. The video card's Pico snoops every ISA memory write
    /// outside its window into its write-only `$8000-$9FFF` area
    /// (Video_PROGRAMMERS_REFERENCE.md section 2.1); writes to unbacked
    /// physical pages (`$80`-`$F7`) always do. Unconfirmed for the PC6502's
    /// on-board RAM, so off by default.
    #[serde(default)]
    pub isa_ram_writes_visible: bool,

    /// ISA I/O port of the sound card's 8255 (its SW2 setting; the low 4
    /// bits are ignored). The CPU sees ISA I/O port N at `$E000 + N`.
    /// DBASIC and wyrmhold use `$230`.
    #[serde(default = "default_sound_io_base")]
    pub sound_io_base: u16,

    /// File that receives bytes printed through the Multi-I/O parallel
    /// port (appended). Unset = no printer attached. Env: `PC6502_PRINTER`.
    #[serde(default)]
    pub printer_output: Option<String>,

    /// S-record boot image (e.g. `pcdos65.s19`: loader, DOS/65 and the
    /// banked driver) put into the disk's boot region, LBA 0-59, at
    /// startup -- what loading it and running the ROM's WBOOT does on the
    /// real machine. Only the in-memory copy changes; the disk image file
    /// is never modified. Unset = boot what is on the disk image.
    /// Env: `PC6502_BOOT_IMAGE`.
    #[serde(default)]
    pub boot_image: Option<String>,

    /// Path to rom.hex Intel HEX file.
    #[serde(default)]
    pub rom_hex: Option<String>,

    /// RTC clock policy: host, fixed, or epoch.
    #[serde(default)]
    pub rtc_policy: RtcPolicy,

    /// Unix timestamp (seconds since 1970-01-01 UTC) used by `fixed` and `epoch`
    /// RTC policies.  Default: 2025-01-01 00:00:00 UTC.
    #[serde(default = "default_rtc_epoch")]
    pub rtc_epoch: u64,

    /// HTTP/WebSocket bind address for the video framebuffer server used by
    /// the console+video on-demand launch path (`run-console-video.sh`).
    /// Not a hardware parameter (unlike the OQ-numbered fields above) --
    /// operational, like `disk_image`/`rom_hex` being overridable paths.
    #[serde(default = "default_video_addr")]
    pub video_addr: String,

    /// Path passed via `--config`, recorded for startup diagnostics.
    /// `None` means compiled defaults (no `--config` flag given). Not itself
    /// a config file key.
    #[serde(skip)]
    pub config_path: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            cpu_subtype: CpuSubtype::Cmos65c02,
            cpu_hz: default_cpu_hz(),
            mmu_power_on_fill: MmuPowerOnFill::Random,
            mmu_task0_alias_defect: false,
            rom_bank: RomBank::Base,
            open_bus: OpenBusPolicy::default(),
            shadow_addr_low: true,
            io_rom_always: false,
            acia_variant: AciaVariant::R6551,
            acia_cts_default: true,
            disk_image: None,
            disk_write_back: true,
            isa_ram_writes_visible: false,
            printer_output: None,
            sound_io_base: default_sound_io_base(),
            boot_image: None,
            rom_hex: None,
            rtc_policy: RtcPolicy::Host,
            rtc_epoch: default_rtc_epoch(),
            video_addr: default_video_addr(),
            config_path: None,
        }
    }
}

/// The real board's CPU (and sound PSG) clock: 2 MHz.
fn default_cpu_hz() -> u64 {
    2_000_000
}

fn default_sound_io_base() -> u16 {
    0x230
}

fn default_true() -> bool {
    true
}

fn default_rtc_epoch() -> u64 {
    1_735_689_600 // 2025-01-01 00:00:00 UTC
}

fn default_video_addr() -> String {
    "0.0.0.0:8090".to_string()
}

impl Config {
    /// Load the configuration the way the emulator binary does.
    ///
    /// `config` is the `--config` path if one was given (relative paths are
    /// taken from the current directory). Without one, [`find_default_config`]
    /// looks for `config/default.toml` so the emulator works from a fresh
    /// clone or an unpacked release with no arguments; if none is found the
    /// compiled defaults are used.
    ///
    /// Precedence, lowest to highest: compiled defaults, config file,
    /// `PC6502_*` environment variables. Command-line flags are applied on
    /// top of this by the caller (`main.rs`).
    pub fn load(config: Option<&str>) -> Self {
        let path = config
            .map(str::to_string)
            .or_else(|| find_default_config().map(|p| p.to_string_lossy().into_owned()));
        let mut cfg = match path {
            Some(p) => Self::load_from_file_path(&p),
            None => Config::default(),
        };

        // Env vars override the config file (see QUICKSTART.md ROM/Disk sections).
        // Their paths are used as given, i.e. relative to the current directory.
        if let Ok(v) = std::env::var("PC6502_ROM_HEX") {
            cfg.rom_hex = Some(v);
        }
        if let Ok(v) = std::env::var("PC6502_DISK_IMG") {
            cfg.disk_image = Some(v);
        }
        if let Ok(v) = std::env::var("PC6502_BOOT_IMAGE") {
            cfg.boot_image = Some(v);
        }
        if let Ok(v) = std::env::var("PC6502_VIDEO_ADDR") {
            cfg.video_addr = v;
        }
        if let Ok(v) = std::env::var("PC6502_PRINTER") {
            cfg.printer_output = Some(v);
        }

        cfg
    }

    /// Read and parse a config file at `path`. Errors are reported on stderr
    /// and fall back to compiled defaults rather than silently pretending the
    /// file loaded (`config_path` stays `None` on failure so
    /// `print_startup_diagnostics` reports "compiled defaults", not the path).
    /// Exposed as `pub` (rather than folded into `load()`) so integration
    /// tests can exercise real-file parsing without faking `argv`.
    ///
    /// Relative file paths inside the config (`rom_hex`, `disk_image`,
    /// `boot_image`, `printer_output`) are resolved against the directory
    /// that holds the config file, not the current directory, so a config
    /// shipped next to its ROM and disk images works from anywhere.
    pub fn load_from_file_path(path: &str) -> Self {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("Config: ERROR — cannot read '{}': {} (using compiled defaults)", path, e);
                eprintln!("Config: cwd is {}", std::env::current_dir().unwrap_or_default().display());
                return Config::default();
            }
        };
        let mut cfg: Config = match toml::from_str(&text) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("Config: ERROR — failed to parse '{}': {} (using compiled defaults)", path, e);
                return Config::default();
            }
        };
        let base = Path::new(path).parent().unwrap_or_else(|| Path::new(""));
        for field in [
            &mut cfg.rom_hex,
            &mut cfg.disk_image,
            &mut cfg.boot_image,
            &mut cfg.printer_output,
        ] {
            if let Some(p) = field.as_mut() {
                *p = resolve_relative(base, p);
            }
        }
        cfg.config_path = Some(path.to_string());
        cfg
    }

    /// Parse a TOML string, propagating parse errors to the caller.
    pub fn from_toml_str(s: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(s)
    }
}

/// Resolve a file path written in a config file against `base`, the
/// directory holding that config file. Absolute paths are returned as is.
/// `has_root()` matters on Windows, where `/tmp/x` has no drive letter and so
/// is not `is_absolute()`, yet is still not relative to the config's folder.
pub fn resolve_relative(base: &Path, p: &str) -> String {
    let path = Path::new(p);
    if p.is_empty() || path.is_absolute() || path.has_root() || base.as_os_str().is_empty() {
        return p.to_string();
    }
    base.join(path).to_string_lossy().into_owned()
}

/// Find `config/default.toml` for a run with no `--config`: first under the
/// current directory (`cargo run` from the crate), then beside the executable
/// and up to three levels above it (an unpacked release keeps `config/` next
/// to the binary; a default `cargo build` puts it in `target/<profile>/`).
pub fn find_default_config() -> Option<PathBuf> {
    let rel = Path::new("config").join("default.toml");
    let mut candidates = vec![rel.clone()];
    if let Ok(exe) = std::env::current_exe() {
        for dir in exe.ancestors().skip(1).take(4) {
            candidates.push(dir.join(&rel));
        }
    }
    candidates.into_iter().find(|p| p.is_file())
}
