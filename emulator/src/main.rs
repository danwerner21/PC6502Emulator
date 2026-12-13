fn main() {
    let cfg = emulator::Config::load();
    eprintln!("Config: disk_image = {:?}", cfg.disk_image);
    eprintln!("Config: rom_hex    = {:?}", cfg.rom_hex);
    let debug = std::env::args().any(|a| a == "--debug");
    let video = std::env::args().any(|a| a == "--video");
    let video_addr = cfg.video_addr.clone();
    let mut machine = emulator::Machine::new(cfg);
    machine.debug = debug;

    if video {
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
