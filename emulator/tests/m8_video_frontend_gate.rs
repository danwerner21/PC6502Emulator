// Gate test for the video web frontend (pe-t6fr /
// specifications/memory-mapped-video-investigation.md §7, M8): "assert
// against the served bytes directly: write known content into VideoCard,
// connect a test WS client (or fetch a snapshot endpoint), assert the
// decoded pixel bytes at known offsets match the expected glyph bitmap" --
// no real browser is available in this sandbox, so every assertion here is
// against bytes decoded from the server's actual wire output.

use emulator::video::VideoCard;
use emulator::video_server::{decode_frame, encode_bmp, spawn_listener, FRAME_H, FRAME_W};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Poke `ch` at text-cell (row, col) with `color` directly into the video
/// card's bank-$F9 char/color convention (bios_video.asm CLEARSCREEN /
/// wyrmhold/video.asm rowbase: offset = row*80+col, color at +$800).
fn poke_cell(video: &mut VideoCard, row: usize, col: usize, ch: u8, color: u8) {
    let cell = (row * 80 + col) as u32;
    video.write(0x1000 + cell, ch);
    video.write(0x1800 + cell, color);
}

#[test]
fn decode_frame_renders_known_glyph_at_known_pixels() {
    let mut video = VideoCard::new();
    // Upload a trivial custom glyph at code $01: a single lit pixel in the
    // top-left corner of the 8x8 cell (bit0 = leftmost, row 0 = top).
    video.write(0x0002, 0x01); // REG_CHARGEN_OFFSET = code 1
    video.write(0x0003, 0b0000_0001); // row 0: leftmost pixel only
    for _ in 0..7 {
        video.write(0x0003, 0x00); // rows 1-7 blank
    }
    poke_cell(&mut video, 0, 0, 0x01, 0x0F); // fg=BRWHITE($F), bg=BLACK($0)

    let rgb = decode_frame(&video);
    assert_eq!(rgb.len(), FRAME_W * FRAME_H * 3);

    // Pixel (0,0) must be lit (foreground, white).
    let px = |x: usize, y: usize| -> [u8; 3] {
        let i = (y * FRAME_W + x) * 3;
        [rgb[i], rgb[i + 1], rgb[i + 2]]
    };
    assert_eq!(px(0, 0), [0xFF, 0xFF, 0xFF], "lit pixel must be foreground white");
    // Pixel (1,0) (still within the same 8x8 cell, bit1) must be background black.
    assert_eq!(px(1, 0), [0x00, 0x00, 0x00], "unlit pixel must be background black");
    // A cell we never touched (row 1) must be entirely background (blank
    // default-font space character, or an unset code -- either way, no lit
    // pixels): spot-check its top-left pixel is black.
    assert_eq!(px(0, 8), [0x00, 0x00, 0x00]);
}

#[test]
fn default_font_renders_a_distinct_from_e() {
    // Regression guard for the "no default font" gap this module fixes
    // (memory: a prior VideoCard had none, breaking wyrmhold's direct-VRAM
    // message log). 'A' and 'e' must decode to genuinely different pixel
    // patterns, not both-blank or identical.
    let mut video = VideoCard::new();
    poke_cell(&mut video, 0, 0, b'A', 0x0F);
    poke_cell(&mut video, 0, 1, b'e', 0x0F);
    let rgb = decode_frame(&video);
    let cell_pixels = |col: usize| -> Vec<u8> {
        let mut v = Vec::new();
        for gy in 0..8 {
            for gx in 0..8 {
                let i = (gy * FRAME_W + col * 8 + gx) * 3;
                v.push(rgb[i]);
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
    let mut video = VideoCard::new();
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

    // BMP rows are bottom-up and BGR order. Row 0 of the image (top) is the
    // LAST row in the file. Sample the top-left pixel (part of the 'X'
    // glyph's cell) via that transform and confirm it round-trips against
    // decode_frame's own RGB buffer.
    let row_bytes = ((FRAME_W * 3 + 3) / 4) * 4;
    let file_y = FRAME_H - 1 - 0; // top image row -> last file row
    let file_row_start = pixel_offset + file_y * row_bytes;
    let (b, g, r) = (
        bmp[file_row_start],
        bmp[file_row_start + 1],
        bmp[file_row_start + 2],
    );
    assert_eq!([r, g, b], [rgb[0], rgb[1], rgb[2]], "BMP pixel (0,0) must match decode_frame RGB (channel-swapped)");
}

/// Bind an ephemeral local port and start the real HTTP/WS server, for
/// end-to-end wire-format tests (not just calling decode_frame directly).
/// The returned `Receiver<u8>` is the CPU-loop side of the keyboard
/// hand-off channel (pe-ke69); most tests in this file ignore it, but it
/// must stay alive for the duration of the test or `Sender::send` in the
/// server's WS reader thread would start erroring.
fn start_test_server() -> (std::net::SocketAddr, Arc<Mutex<VideoCard>>, std::sync::mpsc::Receiver<u8>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let addr = listener.local_addr().unwrap();
    let shared: Arc<Mutex<VideoCard>> = Arc::new(Mutex::new(VideoCard::new()));
    let (kbd_tx, kbd_rx) = std::sync::mpsc::channel();
    spawn_listener(listener, Arc::clone(&shared), kbd_tx);
    (addr, shared, kbd_rx)
}

#[test]
fn http_frame_endpoint_serves_a_valid_bmp_matching_video_state() {
    let (addr, shared, _kbd_rx) = start_test_server();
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

    // Cross-check: the served BMP must reflect the SAME video state as a
    // fresh decode_frame() call on the shared snapshot (proves the server
    // is serving live state, not a stale/synthetic frame).
    let expected_rgb = decode_frame(&shared.lock().unwrap());
    let expected_bmp = encode_bmp(FRAME_W, FRAME_H, &expected_rgb);
    assert_eq!(body, expected_bmp.as_slice());
}

#[test]
fn http_root_serves_html_viewer_page() {
    let (addr, _shared, _kbd_rx) = start_test_server();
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
    let (addr, _shared, _kbd_rx) = start_test_server();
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

#[test]
fn websocket_endpoint_pushes_a_frame_matching_video_state() {
    let (addr, shared, _kbd_rx) = start_test_server();
    {
        let mut video = shared.lock().unwrap();
        poke_cell(&mut video, 5, 6, b'Q', 0x0F);
    }

    let url = format!("ws://{addr}/ws");
    let (mut socket, _response) =
        tungstenite::connect(url).expect("WS client handshake against our own server");

    // Server -> client is still a plain stream of frame pushes (the
    // connection is bidirectional now -- pe-ke69 added client -> server
    // scancode messages on the same socket, see
    // websocket_client_scancode_bytes_reach_keyboard_channel below -- but
    // frame delivery itself is unchanged): the first inbound message is a
    // real frame, not a control/ping round trip.
    let msg = loop {
        match socket.read().expect("read a WS frame") {
            tungstenite::Message::Binary(data) => break data,
            _ => continue,
        }
    };

    assert!(msg.len() >= 4, "WS frame must have at least a width/height header");
    let width = u16::from_le_bytes([msg[0], msg[1]]) as usize;
    let height = u16::from_le_bytes([msg[2], msg[3]]) as usize;
    assert_eq!(width, FRAME_W);
    assert_eq!(height, FRAME_H);
    assert_eq!(msg.len(), 4 + FRAME_W * FRAME_H * 3);

    let expected_rgb = decode_frame(&shared.lock().unwrap());
    assert_eq!(&msg[4..], expected_rgb.as_slice(), "WS-served pixels must match decode_frame on the shared state");
}

// pe-ke69: real keyboard input via the video server's WebSocket. A client
// (browser JS or, here, a real tungstenite client) sends raw PS/2 scancode
// bytes as a binary WS message; the server's dedicated reader thread must
// forward every byte to the keyboard channel, in order, for the CPU loop to
// drain into the Multi-I/O controller (`Bus::push_scancode`).
//
// Gives the connection realistic lifetime before exercising the read path
// (per this project's own past lesson recorded for this exact feature: a
// scancode sent immediately after connecting can race a reader thread's
// first `read()` and succeed even if a read-timeout desync bug is present,
// masking it) by reading a couple of pushed frames first.
#[test]
fn websocket_client_scancode_bytes_reach_keyboard_channel() {
    let (addr, _shared, kbd_rx) = start_test_server();
    let url = format!("ws://{addr}/ws");
    let (mut socket, _response) =
        tungstenite::connect(url).expect("WS client handshake against our own server");

    for _ in 0..3 {
        socket.read().expect("read a pushed video frame");
    }

    // 'w' make code, then its break sequence -- exactly what the browser
    // JS sends for a keydown+keyup of the W key (bios_multi.asm KBD_MAPSTD
    // scancode $1D).
    socket
        .send(tungstenite::Message::Binary(vec![0x1D, 0xF0, 0x1D].into()))
        .expect("send scancode bytes over WS");

    let mut received = Vec::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while received.len() < 3 && std::time::Instant::now() < deadline {
        match kbd_rx.recv_timeout(Duration::from_millis(200)) {
            Ok(b) => received.push(b),
            Err(_) => continue,
        }
    }
    assert_eq!(received, vec![0x1D, 0xF0, 0x1D], "scancode bytes must arrive at the keyboard channel in order");
}
