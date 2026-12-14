use emulator::config::RomBank;

const USAGE: &str = "\
PC6502 emulator

Usage: emulator [OPTIONS]

Options:
  -c, --config <FILE>      Config file (default: config/default.toml in the
                           current directory or beside the executable)
      --rom <FILE>         ROM Intel HEX file (overrides rom_hex)
      --disk <FILE>        Raw disk image for the XT-IDE controller (overrides disk_image)
      --boot-image <FILE>  S-record put into the disk's boot region (overrides boot_image)
      --rom-bank <BANK>    Power-on ROM bank: base or video (overrides rom_bank)
      --video              Serve the video card, keyboard and sound to a web browser
      --video-addr <ADDR>  Address for the web viewer, e.g. 127.0.0.1:8090 (implies --video)
      --debug              Print heartbeat diagnostics to stderr
  -h, --help               Print this help
  -V, --version            Print the version

Precedence: compiled defaults < config file < PC6502_* environment variables
< command-line options. Paths in a config file are relative to that file;
paths on the command line are relative to the current directory.

Ctrl-] exits the emulator.";

#[derive(Default)]
struct Cli {
    config: Option<String>,
    rom: Option<String>,
    disk: Option<String>,
    boot_image: Option<String>,
    rom_bank: Option<RomBank>,
    video: bool,
    video_addr: Option<String>,
    debug: bool,
}

/// Parse the command line. Accepts `--opt value` and `--opt=value`.
/// Returns Err(message) for anything it does not understand.
fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Cli, String> {
    let mut cli = Cli::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n.to_string(), Some(v.to_string())),
            _ => (arg.clone(), None),
        };
        let value = |args: &mut dyn Iterator<Item = String>| -> Result<String, String> {
            match inline.clone().or_else(|| args.next()) {
                Some(v) if !v.is_empty() => Ok(v),
                _ => Err(format!("option '{name}' needs a value")),
            }
        };
        match name.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            "-V" | "--version" => {
                println!("emulator {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "-c" | "--config" => cli.config = Some(value(&mut args)?),
            "--rom" => cli.rom = Some(value(&mut args)?),
            "--disk" => cli.disk = Some(value(&mut args)?),
            "--boot-image" => cli.boot_image = Some(value(&mut args)?),
            "--rom-bank" => {
                cli.rom_bank = Some(match value(&mut args)?.to_ascii_lowercase().as_str() {
                    "base" => RomBank::Base,
                    "video" => RomBank::Video,
                    other => return Err(format!("--rom-bank must be 'base' or 'video', not '{other}'")),
                })
            }
            "--video" if inline.is_none() => cli.video = true,
            "--video-addr" => {
                cli.video_addr = Some(value(&mut args)?);
                cli.video = true;
            }
            "--debug" if inline.is_none() => cli.debug = true,
            _ => return Err(format!("unrecognized argument '{arg}'")),
        }
    }
    Ok(cli)
}

fn main() {
    let cli = match parse_args(std::env::args().skip(1)) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}\n\nRun with --help for the list of options.");
            std::process::exit(2);
        }
    };

    let mut cfg = emulator::Config::load(cli.config.as_deref());
    if let Some(v) = cli.rom {
        cfg.rom_hex = Some(v);
    }
    if let Some(v) = cli.disk {
        cfg.disk_image = Some(v);
    }
    if let Some(v) = cli.boot_image {
        cfg.boot_image = Some(v);
    }
    if let Some(v) = cli.rom_bank {
        cfg.rom_bank = v;
    }
    if let Some(v) = cli.video_addr {
        cfg.video_addr = v;
    }

    eprintln!("Config: disk_image = {:?}", cfg.disk_image);
    eprintln!("Config: rom_hex    = {:?}", cfg.rom_hex);
    let video_addr = cfg.video_addr.clone();
    let mut machine = emulator::Machine::new(cfg);
    machine.debug = cli.debug;

    if cli.video {
        let shared: emulator::video_server::SharedVideo = Default::default();
        let audio: emulator::video_server::SharedAudio = Default::default();
        let (input_tx, input_rx) = std::sync::mpsc::channel::<emulator::video_server::HostInput>();
        match emulator::video_server::spawn(&video_addr, shared.clone(), audio.clone(), input_tx) {
            Ok(_) => {
                eprintln!("Video: serving http://{video_addr}/  (frame: /frame, ws: /ws)");
                machine.run_with_video(shared, audio, input_rx);
            }
            Err(e) => {
                eprintln!("Video: ERROR — could not bind {video_addr}: {e} (running console-only)");
                machine.run();
            }
        }
    } else {
        machine.run();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &[&str]) -> Result<Cli, String> {
        parse_args(s.iter().map(|a| a.to_string()))
    }

    #[test]
    fn no_args_is_ok() {
        let c = parse(&[]).unwrap();
        assert!(c.config.is_none() && !c.video && !c.debug);
    }

    #[test]
    fn separate_and_inline_values() {
        let c = parse(&["--config", "a.toml", "--rom=r.hex", "-c", "b.toml", "--disk", "d.img"]).unwrap();
        assert_eq!(c.config.as_deref(), Some("b.toml"));
        assert_eq!(c.rom.as_deref(), Some("r.hex"));
        assert_eq!(c.disk.as_deref(), Some("d.img"));
    }

    #[test]
    fn video_addr_implies_video() {
        let c = parse(&["--video-addr", "127.0.0.1:9000"]).unwrap();
        assert!(c.video);
        assert_eq!(c.video_addr.as_deref(), Some("127.0.0.1:9000"));
    }

    #[test]
    fn rom_bank_values() {
        assert!(matches!(parse(&["--rom-bank", "VIDEO"]).unwrap().rom_bank, Some(RomBank::Video)));
        assert!(parse(&["--rom-bank", "other"]).is_err());
    }

    #[test]
    fn errors() {
        assert!(parse(&["--bogus"]).is_err());
        assert!(parse(&["--config"]).is_err());
        assert!(parse(&["--video=x"]).is_err());
        assert!(parse(&["--rom="]).is_err());
    }
}
