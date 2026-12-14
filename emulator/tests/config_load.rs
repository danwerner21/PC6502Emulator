//! Integration tests for `Config::load_from_file_path`, the real-file-on-disk
//! path behind `Config::load()`. `load()` also searches for a default config
//! and reads env vars, so these exercise the file-reading/parsing
//! helper directly with real temp files.

use emulator::config::{AciaVariant, Config, CpuSubtype, MmuPowerOnFill, RomBank, RtcPolicy};

/// Build a unique path under the OS temp dir for this test, so parallel test
/// threads (all sharing one process id) don't collide on the same file.
fn temp_path(label: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("pc6502-config-load-test-{}-{}.toml", std::process::id(), label))
}

#[test]
fn missing_file_falls_back_to_defaults() {
    let path = temp_path("missing");
    // Ensure it really doesn't exist.
    let _ = std::fs::remove_file(&path);

    let cfg = Config::load_from_file_path(path.to_str().unwrap());

    assert_eq!(cfg.disk_image, None);
    assert_eq!(cfg.rom_hex, None);
    assert_eq!(cfg.config_path, None);
}

#[test]
fn minimal_config_sets_disk_and_rom_paths() {
    let path = temp_path("minimal");
    std::fs::write(&path, "disk_image = \"/tmp/test.img\"\nrom_hex = \"/tmp/test.hex\"\n").unwrap();

    let cfg = Config::load_from_file_path(path.to_str().unwrap());

    assert_eq!(cfg.disk_image, Some("/tmp/test.img".to_string()));
    assert_eq!(cfg.rom_hex, Some("/tmp/test.hex".to_string()));
    assert_eq!(cfg.config_path, Some(path.to_str().unwrap().to_string()));

    let _ = std::fs::remove_file(&path);
}

#[test]
fn full_config_round_trips_all_top_level_keys_and_open_bus() {
    let path = temp_path("full");
    let toml = r#"
cpu_subtype = "cmos65c02"
cpu_hz = 2000000
mmu_power_on_fill = "zero"
mmu_task0_alias_defect = true
rom_bank = "video"
shadow_addr_low = false
io_rom_always = true
acia_variant = "w65c51n"
acia_cts_default = false
disk_image = "/tmp/full-disk.img"
rom_hex = "/tmp/full-rom.hex"
rtc_policy = "fixed"
rtc_epoch = 999999999

[open_bus]
value = 255
"#;
    std::fs::write(&path, toml).unwrap();

    let cfg = Config::load_from_file_path(path.to_str().unwrap());

    assert!(matches!(cfg.cpu_subtype, CpuSubtype::Cmos65c02));
    assert_eq!(cfg.cpu_hz, 2_000_000);
    assert!(matches!(cfg.mmu_power_on_fill, MmuPowerOnFill::Zero));
    assert_eq!(cfg.mmu_task0_alias_defect, true);
    assert!(matches!(cfg.rom_bank, RomBank::Video));
    assert_eq!(cfg.shadow_addr_low, false);
    assert_eq!(cfg.io_rom_always, true);
    assert!(matches!(cfg.acia_variant, AciaVariant::W65c51n));
    assert_eq!(cfg.acia_cts_default, false);
    assert_eq!(cfg.disk_image, Some("/tmp/full-disk.img".to_string()));
    assert_eq!(cfg.rom_hex, Some("/tmp/full-rom.hex".to_string()));
    assert!(matches!(cfg.rtc_policy, RtcPolicy::Fixed));
    assert_eq!(cfg.rtc_epoch, 999_999_999);
    assert_eq!(cfg.open_bus.value, 255);

    let _ = std::fs::remove_file(&path);
}

#[test]
fn malformed_toml_falls_back_to_defaults() {
    let path = temp_path("malformed");
    std::fs::write(&path, "this is not valid toml === [[[\n").unwrap();

    let cfg = Config::load_from_file_path(path.to_str().unwrap());

    assert_eq!(cfg.disk_image, None);
    assert_eq!(cfg.rom_hex, None);
    assert_eq!(cfg.config_path, None);

    let _ = std::fs::remove_file(&path);
}

#[test]
fn relative_paths_resolve_against_config_dir() {
    let dir = std::env::temp_dir().join(format!("pc6502-config-rel-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("my.toml");
    let abs = std::env::temp_dir().join("abs-disk.img");
    std::fs::write(
        &path,
        format!(
            "rom_hex = \"../roms/rom.hex\"\nboot_image = \"boot.s19\"\ndisk_image = {:?}\n",
            abs.to_str().unwrap()
        ),
    )
    .unwrap();

    let cfg = Config::load_from_file_path(path.to_str().unwrap());

    let expect = |rel: &str| Some(dir.join(rel).to_string_lossy().into_owned());
    assert_eq!(cfg.rom_hex, expect("../roms/rom.hex"));
    assert_eq!(cfg.boot_image, expect("boot.s19"));
    assert_eq!(cfg.disk_image, Some(abs.to_str().unwrap().to_string()));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn shipped_default_config_points_at_real_files() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/config/default.toml");
    let cfg = Config::load_from_file_path(path);
    for p in [&cfg.rom_hex, &cfg.boot_image, &cfg.disk_image] {
        let p = p.as_deref().expect("default.toml should set rom_hex, boot_image and disk_image");
        assert!(std::path::Path::new(p).is_file(), "default.toml points at missing file {p}");
    }
}
