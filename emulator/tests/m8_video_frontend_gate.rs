// Gate test for the video web frontend (pe-t6fr /
// specifications/memory-mapped-video-investigation.md §7, M8): "assert
// against the served bytes directly: write known content into VideoCard,
// connect a test WS client (or fetch a snapshot endpoint), assert the
// decoded pixel bytes at known offsets match the expected glyph bitmap" --
// no real browser is available in this sandbox, so every assertion here is
// against bytes decoded from the server's actual wire output.
//
// Geometry follows Video_PROGRAMMERS_REFERENCE.md section 5: the /frame
// snapshot is the card's 640x480 VGA output (48 black lines above, each
// source line drawn twice, text image 560 pixels wide after a 40 pixel
// border, 7x8 character cells).

use emulator::video::{VideoCard, REG_80COL, SRC_H, SRC_W};
use emulator::video_server::{
    decode_frame, encode_bmp, spawn_listener, HostInput, SharedAudio, FRAME_H, FRAME_W, MSG_AUDIO, MSG_VIDEO,
    WS_HEADER_LEN,
};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A card in 80-column text mode, the layout BIOS and wyrmhold use.
fn text80_card() -> VideoCard {
    let mut video = VideoCard::new();
    video.write(REG_80COL as u32, 0x01);
    video
}

/// Poke `ch` at text-cell (row, col) with `color` into text page 1
/// (bios_video.asm CLEARSCREEN / wyrmhold/video.asm rowbase: window offset
/// $1000 + row*80+col, color at +$800).
fn poke_cell(video: &mut VideoCard, row: usize, col: usize, ch: u8, color: u8) {
    let cell = (row * 80 + col) as u32;
    video.write(0x1000 + cell, ch);
    video.write(0x1800 + cell, color);
}

/// RGB of VGA pixel (x, y) in a `decode_frame` buffer.
fn px(rgb: &[u8], x: usize, y: usize) -> [u8; 3] {
    let i = (y * FRAME_W + x) * 3;
    [rgb[i], rgb[i + 1], rgb[i + 2]]
}

/// VGA coordinates of glyph pixel (gx, gy) in 80-column text cell (row, col).
fn cell_xy(row: usize, col: usize, gx: usize, gy: usize) -> (usize, usize) {
    (40 + col * 7 + gx, 48 + (row * 8 + gy) * 2)
}

#[test]
fn decode_frame_renders_known_glyph_at_known_pixels() {
    let mut video = text80_card();
    // Custom glyph $01: a single lit pixel in the top-left corner of the
    // 7x8 cell (bit0 = leftmost, row 0 = top).
    video.write(0x0002, 0x01); // REG_CHARGEN_OFFSET = code 1
    video.write(0x0003, 0b0000_0001); // row 0: leftmost pixel only
    for _ in 0..7 {
        video.write(0x0003, 0x00); // rows 1-7 blank
    }
    poke_cell(&mut video, 0, 0, 0x01, 0x0F); // fg=white($F), bg=black($0)

    let rgb = decode_frame(&video);
    assert_eq!(rgb.len(), FRAME_W * FRAME_H * 3);
    assert_eq!((FRAME_W, FRAME_H), (640, 480));

    let (x, y) = cell_xy(0, 0, 0, 0);
    assert_eq!(px(&rgb, x, y), [0xFF, 0xFF, 0xFF], "lit pixel must be foreground white");
    assert_eq!(px(&rgb, x, y + 1), [0xFF, 0xFF, 0xFF], "each source line is drawn twice");
    assert_eq!(px(&rgb, x + 1, y), [0x00, 0x00, 0x00], "unlit pixel must be background black");
    assert_eq!(px(&rgb, x, 0), [0x00, 0x00, 0x00], "48-line top border");
    // A cell we never touched (row 1) must be background.
    let (x1, y1) = cell_xy(1, 0, 0, 0);
    assert_eq!(px(&rgb, x1, y1), [0x00, 0x00, 0x00]);
}

#[test]
fn default_font_renders_a_distinct_from_e() {
    // Regression guard for the "no default font" gap (a prior VideoCard
    // had none, breaking wyrmhold's direct-VRAM message log). 'A' and 'e'
    // must decode to genuinely different pixel patterns.
    let mut video = text80_card();
    poke_cell(&mut video, 0, 0, b'A', 0x0F);
    poke_cell(&mut video, 0, 1, b'e', 0x0F);
    let rgb = decode_frame(&video);
    let cell_pixels = |col: usize| -> Vec<u8> {
        let mut v = Vec::new();
        for gy in 0..8 {
            for gx in 0..7 {
                let (x, y) = cell_xy(0, col, gx, gy);
                v.push(px(&rgb, x, y)[0]);
            }
        }
        v
    };
    let a = cell_pixels(0);
    let e = cell_pixels(1);
    assert!(a.iter().any(|&b| b != 0), "'A' must render at least one lit pixel");
    assert!(e.iter().any(|&b| b != 0), "'e' must render at least one lit pixel");
    assert_ne!(a, e, "'A' and 'e' must render as visibly different glyphs");
}

#[test]
fn encode_bmp_has_correct_header_and_pixel_data() {
    let mut video = text80_card();
    poke_cell(&mut video, 0, 0, b'X', 0x0F);
    let rgb = decode_frame(&video);
    let bmp = encode_bmp(FRAME_W, FRAME_H, &rgb);

    assert_eq!(&bmp[0..2], b"BM", "BMP magic");
    let width = i32::from_le_bytes(bmp[18..22].try_into().unwrap());
    let height = i32::from_le_bytes(bmp[22..26].try_into().unwrap());
    assert_eq!(width, FRAME_W as i32);
    assert_eq!(height, FRAME_H as i32, "bottom-up BMP: positive height");
    let bpp = u16::from_le_bytes(bmp[28..30].try_into().unwrap());
    assert_eq!(bpp, 24);
    let pixel_offset = u32::from_le_bytes(bmp[10..14].try_into().unwrap()) as usize;
    assert_eq!(pixel_offset, 54);

    // BMP rows are bottom-up and BGR order. Sample a pixel inside the 'X'
    // cell via that transform and confirm it round-trips against
    // decode_frame's own RGB buffer.
    let (x, y) = cell_xy(0, 0, 1, 0);
    let row_bytes = ((FRAME_W * 3 + 3) / 4) * 4;
    let file_row_start = pixel_offset + (FRAME_H - 1 - y) * row_bytes + x * 3;
    let (b, g, r) = (bmp[file_row_start], bmp[file_row_start + 1], bmp[file_row_start + 2]);
    assert_eq!([r, g, b], px(&rgb, x, y), "BMP pixel must match decode_frame RGB (channel-swapped)");
}

/// Bind an ephemeral local port and start the real HTTP/WS server, for
/// end-to-end wire-format tests (not just calling decode_frame directly).
/// The returned receiver is the CPU-loop side of the browser input channel
/// (pe-ke69); it must stay alive for the duration of the test or `send` in
/// the server's WS reader thread would start erroring.
fn start_test_server() -> (std::net::SocketAddr, Arc<Mutex<VideoCard>>, std::sync::mpsc::Receiver<HostInput>) {
    let (addr, shared, _audio, input_rx) = start_test_server_with_audio();
    (addr, shared, input_rx)
}

fn start_test_server_with_audio(
) -> (std::net::SocketAddr, Arc<Mutex<VideoCard>>, SharedAudio, std::sync::mpsc::Receiver<HostInput>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let addr = listener.local_addr().unwrap();
    let shared: Arc<Mutex<VideoCard>> = Arc::new(Mutex::new(text80_card()));
    let audio: SharedAudio = Default::default();
    let (input_tx, input_rx) = std::sync::mpsc::channel();
    spawn_listener(listener, Arc::clone(&shared), Arc::clone(&audio), input_tx);
    (addr, shared, audio, input_rx)
}

#[test]
fn http_frame_endpoint_serves_a_valid_bmp_matching_video_state() {
    let (addr, shared, _input_rx) = start_test_server();
    {
        let mut video = shared.lock().unwrap();
        poke_cell(&mut video, 2, 3, b'Z', 0x0F);
    }

    let mut stream = TcpStream::connect(addr).expect("connect to /frame");
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    stream
        .write_all(format!("GET /frame HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").as_bytes())
        .unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();

    let header_end = response
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("HTTP header terminator");
    let headers = String::from_utf8_lossy(&response[..header_end]);
    assert!(headers.starts_with("HTTP/1.1 200"), "headers: {headers}");
    assert!(headers.to_ascii_lowercase().contains("content-type: image/bmp"), "headers: {headers}");

    let body = &response[header_end + 4..];
    assert_eq!(&body[0..2], b"BM", "served /frame body must be a BMP");

    // The served BMP must reflect the SAME video state as a fresh
    // decode_frame() of the shared snapshot (live state, not a stale or
    // synthetic frame).
    let expected_rgb = decode_frame(&shared.lock().unwrap());
    let expected_bmp = encode_bmp(FRAME_W, FRAME_H, &expected_rgb);
    assert_eq!(body, expected_bmp.as_slice());
}

#[test]
fn http_root_serves_html_viewer_page() {
    let (addr, _shared, _input_rx) = start_test_server();
    let mut stream = TcpStream::connect(addr).expect("connect to /");
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    stream
        .write_all(format!("GET / HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").as_bytes())
        .unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let text = String::from_utf8_lossy(&response);
    assert!(text.starts_with("HTTP/1.1 200"));
    assert!(text.to_ascii_lowercase().contains("content-type: text/html"));
    assert!(text.contains("<canvas"), "viewer page must contain a canvas element");
    assert!(text.contains("/ws"), "viewer page must reference the WebSocket endpoint");
}

#[test]
fn unknown_path_returns_404() {
    let (addr, _shared, _input_rx) = start_test_server();
    let mut stream = TcpStream::connect(addr).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    stream
        .write_all(format!("GET /nope HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").as_bytes())
        .unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let text = String::from_utf8_lossy(&response);
    assert!(text.starts_with("HTTP/1.1 404"), "response: {text}");
}

type Client = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>;

/// Next binary message of the given type (`MSG_VIDEO` or `MSG_AUDIO`).
fn read_typed(socket: &mut Client, ty: u8) -> Vec<u8> {
    loop {
        match socket.read().expect("read a WS frame") {
            tungstenite::Message::Binary(data) if data.first() == Some(&ty) => break data.to_vec(),
            _ => continue,
        }
    }
}

fn read_binary(socket: &mut Client) -> Vec<u8> {
    read_typed(socket, MSG_VIDEO)
}

#[test]
fn websocket_endpoint_pushes_indexed_frame_matching_video_state() {
    let (addr, shared, _input_rx) = start_test_server();
    {
        let mut video = shared.lock().unwrap();
        poke_cell(&mut video, 5, 6, b'Q', 0x1E);
    }

    let url = format!("ws://{addr}/ws");
    let (mut socket, _response) =
        tungstenite::connect(url).expect("WS client handshake against our own server");
    let msg = read_binary(&mut socket);

    assert_eq!(msg[0], MSG_VIDEO);
    assert_eq!(u16::from_le_bytes([msg[1], msg[2]]) as usize, SRC_W);
    assert_eq!(u16::from_le_bytes([msg[3], msg[4]]) as usize, SRC_H);
    assert_eq!(msg.len(), WS_HEADER_LEN + SRC_W * SRC_H);

    let frame = shared.lock().unwrap().render();
    assert_eq!(msg[5] & 1, frame.scanlines as u8);
    let palette: Vec<u8> = frame.palette.iter().flat_map(|c| c.iter().copied()).collect();
    assert_eq!(&msg[6..WS_HEADER_LEN], palette.as_slice(), "palette must be sent with the frame");
    assert_eq!(&msg[WS_HEADER_LEN..], frame.pixels.as_slice(), "WS pixels must match render() of the shared state");
}

#[test]
fn websocket_sends_a_new_frame_only_after_a_change() {
    let (addr, shared, _input_rx) = start_test_server();
    let url = format!("ws://{addr}/ws");
    let (mut socket, _response) = tungstenite::connect(url).expect("WS handshake");
    let first = read_binary(&mut socket);
    {
        let mut video = shared.lock().unwrap();
        poke_cell(&mut video, 0, 0, b'M', 0x0F);
    }
    let second = read_binary(&mut socket);
    assert_ne!(first, second, "the frame after a change must show it");
}

// pe-ke69: real keyboard input via the video server's WebSocket. A client
// (browser JS or, here, a real tungstenite client) sends raw PS/2 scancode
// bytes as a binary WS message; the server's dedicated reader thread must
// forward every byte, in order, for the CPU loop to drain into the
// Multi-I/O controller (`Bus::push_scancode`).
//
// Gives the connection realistic lifetime before exercising the read path
// (a scancode sent immediately after connecting can race a reader thread's
// first `read()` and succeed even if a read-timeout desync bug is present,
// masking it) by reading a pushed frame first.
#[test]
fn websocket_client_scancode_bytes_reach_input_channel() {
    let (addr, _shared, input_rx) = start_test_server();
    let url = format!("ws://{addr}/ws");
    let (mut socket, _response) =
        tungstenite::connect(url).expect("WS client handshake against our own server");
    let _ = read_binary(&mut socket);

    // 'w' make code, then its break sequence -- exactly what the browser
    // JS sends for a keydown+keyup of the W key.
    socket
        .send(tungstenite::Message::Binary(vec![0x1D, 0xF0, 0x1D].into()))
        .expect("send scancode bytes over WS");
    socket
        .send(tungstenite::Message::Text("M 4 -2 1".into()))
        .expect("send a mouse message over WS");
    socket
        .send(tungstenite::Message::Text("J 1 17".into()))
        .expect("send a joystick message over WS");

    let mut received = Vec::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while received.len() < 5 && std::time::Instant::now() < deadline {
        if let Ok(ev) = input_rx.recv_timeout(Duration::from_millis(200)) {
            received.push(ev);
        }
    }
    assert_eq!(
        received,
        vec![
            HostInput::Key(0x1D),
            HostInput::Key(0xF0),
            HostInput::Key(0x1D),
            HostInput::Mouse { dx: 4, dy: -2, buttons: 1 },
            HostInput::Joystick { port: 1, pressed: 17 },
        ],
        "input must arrive at the channel in order"
    );
}

#[test]
fn websocket_streams_audio_pushed_after_connecting() {
    let (addr, _shared, audio, _input_rx) = start_test_server_with_audio();
    audio.lock().unwrap().push(&[9, 9]); // before connecting: not replayed
    let url = format!("ws://{addr}/ws");
    let (mut socket, _response) = tungstenite::connect(url).expect("WS handshake");
    let _ = read_binary(&mut socket); // the connection is up and pushing
    audio.lock().unwrap().push(&[100, -100, 200, -200]);
    let msg = read_typed(&mut socket, MSG_AUDIO);
    assert_eq!(u32::from_le_bytes(msg[1..5].try_into().unwrap()), emulator::sound::SAMPLE_RATE);
    let samples: Vec<i16> = msg[5..].chunks(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    assert_eq!(samples, vec![100, -100, 200, -200]);
}
