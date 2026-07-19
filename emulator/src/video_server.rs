//! Human-facing video output: decode `VideoCard` state into pixels and
//! serve them over plain HTTP (`/frame`, a BMP snapshot) and WebSocket
//! (`/ws`, a small push-only binary protocol) to a browser `<canvas>`.
//!
//! Per `specifications/memory-mapped-video-investigation.md` §6-7 (M8):
//! this is a local web server, not a native window, because this project's
//! actual runtime is a headless-by-default sandbox with no display server.
//! Only text mode + character-generator glyphs are decoded (investigation
//! doc §4.5: DOS/65, Speedscript, and wyrmhold are all text-mode-only;
//! LORES/HIRES/QUAD/MONO bitmap decode is DBASIC-only and out of scope for
//! the Wyrmhold-scoped bead this module was built for, pe-t6fr).
//!
//! Concurrency model: the CPU thread owns the real `Bus`/`VideoCard` and
//! periodically clones a snapshot into `SharedVideo` (a mutex is cheap here
//! -- the clone is ~32 KiB and happens a handful of times a second, not per
//! bus access). Each HTTP/WS connection runs on its own thread and only
//! ever locks long enough to clone the latest snapshot back out.

use crate::video::{VideoCard, TEXT_BANK, TEXT_CHAR_BASE, TEXT_COLOR_BASE};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use tungstenite::handshake::derive_accept_key;
use tungstenite::protocol::Role;
use tungstenite::{Message, WebSocket};

/// Shared, cheap-to-clone snapshot of video card state. The CPU thread
/// (`emulator::run_with_video`) writes it; server threads only read it.
pub type SharedVideo = Arc<Mutex<VideoCard>>;

pub const COLS: usize = 80;
pub const ROWS: usize = 24;
const GLYPH_W: usize = 8;
const GLYPH_H: usize = 8;
pub const FRAME_W: usize = COLS * GLYPH_W; // 640
pub const FRAME_H: usize = ROWS * GLYPH_H; // 192

/// How often each WebSocket connection pushes a fresh frame.
const PUSH_INTERVAL: Duration = Duration::from_millis(100); // 10 fps

/// 4-bit color nibble -> RGB. `bios_video.asm`/`wyrmhold/defines.asm` name
/// 16 colors (`CO_BLACK`.."CO_BRWHITE`) but no reviewed source gives RGB
/// values for them -- this is a reasonable, internally-consistent choice
/// (a standard-EGA-shaped ramp keyed to each name), not a confirmed
/// hardware palette.
fn palette(nibble: u8) -> [u8; 3] {
    const TABLE: [[u8; 3]; 16] = [
        [0x00, 0x00, 0x00], // 0 BLACK
        [0x00, 0x00, 0xAA], // 1 BLUE
        [0x00, 0xAA, 0x00], // 2 GREEN
        [0x00, 0xAA, 0xAA], // 3 TURQ
        [0xAA, 0x00, 0x00], // 4 RED
        [0xAA, 0x00, 0xAA], // 5 VIOLET
        [0xAA, 0x55, 0x00], // 6 BROWN
        [0x55, 0xAA, 0xAA], // 7 CYAN
        [0x55, 0x55, 0x55], // 8 GREY
        [0x55, 0x55, 0xFF], // 9 BRBLUE
        [0x55, 0xFF, 0x55], // A BRGREEN
        [0x55, 0xFF, 0xFF], // B BRTURQ
        [0xFF, 0x55, 0x55], // C BRRED
        [0xFF, 0x55, 0xFF], // D BRPURPLE
        [0xFF, 0xFF, 0x55], // E BRYELLOW
        [0xFF, 0xFF, 0xFF], // F BRWHITE
    ];
    TABLE[(nibble & 0x0F) as usize]
}

/// Decode the current text+color+chargen state into an RGB24 pixel buffer,
/// row-major, top-to-bottom / left-to-right, `FRAME_W`x`FRAME_H`.
///
/// Cell layout matches `bios_video.asm` CLEARSCREEN / `wyrmhold/video.asm`
/// rowbase: bank `TEXT_BANK` ($F9), offset `TEXT_CHAR_BASE + row*80+col` is
/// the character, `TEXT_COLOR_BASE + row*80+col` is `(bg<<4)|fg`
/// (`wyrmhold/defines.asm:78`). Glyph bit0 is the leftmost displayed pixel
/// (`wyrmhold/tiles.asm:11-13`).
pub fn decode_frame(video: &VideoCard) -> Vec<u8> {
    let mut pixels = vec![0u8; FRAME_W * FRAME_H * 3];
    for row in 0..ROWS {
        for col in 0..COLS {
            let cell = (row * COLS + col) as u16;
            let ch = video.bank_byte(TEXT_BANK, TEXT_CHAR_BASE + cell);
            let color = video.bank_byte(TEXT_BANK, TEXT_COLOR_BASE + cell);
            let fg = palette(color & 0x0F);
            let bg = palette((color >> 4) & 0x0F);
            for gy in 0..GLYPH_H {
                let scan = video.glyph_row(ch, gy);
                let py = row * GLYPH_H + gy;
                for gx in 0..GLYPH_W {
                    let lit = (scan >> gx) & 1 != 0;
                    let rgb = if lit { fg } else { bg };
                    let px = col * GLYPH_W + gx;
                    let idx = (py * FRAME_W + px) * 3;
                    pixels[idx] = rgb[0];
                    pixels[idx + 1] = rgb[1];
                    pixels[idx + 2] = rgb[2];
                }
            }
        }
    }
    pixels
}

/// Encode an RGB24 buffer as an uncompressed 24bpp Windows BMP.
pub fn encode_bmp(width: usize, height: usize, rgb: &[u8]) -> Vec<u8> {
    assert_eq!(rgb.len(), width * height * 3);
    let row_bytes = width * 3;
    let padded_row_bytes = (row_bytes + 3) & !3;
    let pixel_data_len = padded_row_bytes * height;
    let file_size = 14 + 40 + pixel_data_len;

    let mut out = Vec::with_capacity(file_size);
    // BITMAPFILEHEADER
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(file_size as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // reserved
    out.extend_from_slice(&54u32.to_le_bytes()); // pixel data offset
    // BITMAPINFOHEADER
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(height as i32).to_le_bytes()); // positive = bottom-up
    out.extend_from_slice(&1u16.to_le_bytes()); // planes
    out.extend_from_slice(&24u16.to_le_bytes()); // bpp
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB, no compression
    out.extend_from_slice(&(pixel_data_len as u32).to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    // Pixel data: bottom-up rows, BGR byte order, padded to 4 bytes.
    for y in (0..height).rev() {
        let row_start = y * row_bytes;
        for x in 0..width {
            let i = row_start + x * 3;
            out.push(rgb[i + 2]); // B
            out.push(rgb[i + 1]); // G
            out.push(rgb[i]); // R
        }
        for _ in row_bytes..padded_row_bytes {
            out.push(0);
        }
    }
    out
}

/// Binary WS frame message: `width:u16 LE, height:u16 LE, RGB24 bytes`.
fn encode_ws_frame(video: &VideoCard) -> Vec<u8> {
    let rgb = decode_frame(video);
    let mut msg = Vec::with_capacity(4 + rgb.len());
    msg.extend_from_slice(&(FRAME_W as u16).to_le_bytes());
    msg.extend_from_slice(&(FRAME_H as u16).to_le_bytes());
    msg.extend_from_slice(&rgb);
    msg
}

const VIEWER_HTML: &str = r#"<!doctype html>
<html>
<head>
<meta charset="utf-8">
<title>PC6502 Video</title>
<style>
  body { background: #111; color: #ccc; font-family: monospace; text-align: center; }
  canvas { image-rendering: pixelated; border: 1px solid #444; margin-top: 1em; }
</style>
</head>
<body>
<h3>PC6502 memory-mapped video card</h3>
<canvas id="c" width="640" height="192" style="width:1280px;height:384px;"></canvas>
<p id="status">connecting...</p>
<script>
  const canvas = document.getElementById('c');
  const ctx = canvas.getContext('2d');
  const status = document.getElementById('status');
  function connect() {
    const ws = new WebSocket((location.protocol === 'https:' ? 'wss://' : 'ws://') + location.host + '/ws');
    ws.binaryType = 'arraybuffer';
    ws.onopen = () => { status.textContent = 'connected'; };
    ws.onclose = () => { status.textContent = 'disconnected, retrying...'; setTimeout(connect, 1000); };
    ws.onerror = () => { ws.close(); };
    ws.onmessage = (ev) => {
      const buf = new Uint8Array(ev.data);
      const w = buf[0] | (buf[1] << 8);
      const h = buf[2] | (buf[3] << 8);
      if (canvas.width !== w) canvas.width = w;
      if (canvas.height !== h) canvas.height = h;
      const img = ctx.createImageData(w, h);
      let si = 4, di = 0;
      for (let i = 0; i < w * h; i++) {
        img.data[di++] = buf[si++];
        img.data[di++] = buf[si++];
        img.data[di++] = buf[si++];
        img.data[di++] = 255;
      }
      ctx.putImageData(img, 0, 0);
    };
  }
  connect();
</script>
</body>
</html>
"#;

struct Request {
    path: String,
    headers: std::collections::HashMap<String, String>,
}

/// Read and parse an HTTP/1.1 request line + headers from `stream`,
/// stopping exactly at the blank line so no bytes belonging to a
/// subsequent WebSocket frame are consumed. Deliberately reads one byte at
/// a time (no internal buffering ahead of the terminator) so the raw
/// `TcpStream` can be handed to `WebSocket::from_raw_socket` afterward with
/// its read position exactly at the start of the WS byte stream.
fn read_request(stream: &mut TcpStream) -> std::io::Result<Request> {
    let mut header_bytes = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        stream.read_exact(&mut byte)?;
        header_bytes.push(byte[0]);
        if header_bytes.ends_with(b"\r\n\r\n") {
            break;
        }
        if header_bytes.len() > 16 * 1024 {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "headers too large"));
        }
    }
    let text = String::from_utf8_lossy(&header_bytes);
    let mut lines = text.lines();
    let request_line = lines.next().unwrap_or("");
    let path = request_line.split_whitespace().nth(1).unwrap_or("/").to_string();
    let mut headers = std::collections::HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    Ok(Request { path, headers })
}

fn write_http_response(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

/// Complete a WebSocket upgrade by hand (compute `Sec-WebSocket-Accept`,
/// write the `101` response ourselves) so the same TCP port can also serve
/// plain HTTP (`/frame`, `/`) -- `tungstenite::accept()` alone would try to
/// read+parse the HTTP request itself, colliding with `read_request`
/// already having consumed it. `WebSocket::from_raw_socket` is documented
/// for exactly this "I already did the handshake" case.
fn upgrade_to_websocket(mut stream: TcpStream, req: &Request) -> std::io::Result<WebSocket<TcpStream>> {
    let key = req
        .headers
        .get("sec-websocket-key")
        .cloned()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "missing Sec-WebSocket-Key"))?;
    let accept = derive_accept_key(key.as_bytes());
    let response = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
    );
    stream.write_all(response.as_bytes())?;
    stream.flush()?;
    Ok(WebSocket::from_raw_socket(stream, Role::Server, None))
}

fn is_websocket_upgrade(req: &Request) -> bool {
    req.headers.get("upgrade").map(|v| v.eq_ignore_ascii_case("websocket")).unwrap_or(false)
}

fn handle_connection(mut stream: TcpStream, shared: &SharedVideo) {
    let _ = stream.set_nodelay(true);
    let req = match read_request(&mut stream) {
        Ok(r) => r,
        Err(_) => return,
    };

    if req.path == "/ws" && is_websocket_upgrade(&req) {
        let mut ws = match upgrade_to_websocket(stream, &req) {
            Ok(ws) => ws,
            Err(_) => return,
        };
        // Push-only: this server never expects client messages (no video-
        // console keyboard input in this bead's scope), so it never calls
        // `.read()` -- sidesteps the read-timeout WS desync documented for
        // an earlier iteration of this feature. A write error (client gone)
        // ends the loop.
        loop {
            let frame = {
                let video = shared.lock().unwrap();
                encode_ws_frame(&video)
            };
            if ws.write(Message::Binary(frame.into())).is_err() {
                break;
            }
            if ws.flush().is_err() {
                break;
            }
            thread::sleep(PUSH_INTERVAL);
        }
        return;
    }

    match req.path.as_str() {
        "/frame" => {
            let rgb = {
                let video = shared.lock().unwrap();
                decode_frame(&video)
            };
            let bmp = encode_bmp(FRAME_W, FRAME_H, &rgb);
            write_http_response(&mut stream, "200 OK", "image/bmp", &bmp);
        }
        "/" | "/index.html" => {
            write_http_response(&mut stream, "200 OK", "text/html; charset=utf-8", VIEWER_HTML.as_bytes());
        }
        _ => {
            write_http_response(&mut stream, "404 Not Found", "text/plain", b"not found");
        }
    }
}

/// Bind `addr` and spawn a background thread that accepts connections and
/// serves `/`, `/frame`, and `/ws` from `shared`. Returns once bound (so a
/// busy/invalid address fails synchronously); the accept loop itself runs
/// on the returned thread.
pub fn spawn(addr: &str, shared: SharedVideo) -> std::io::Result<thread::JoinHandle<()>> {
    let listener = TcpListener::bind(addr)?;
    Ok(spawn_listener(listener, shared))
}

/// Like `spawn`, but takes an already-bound listener -- lets callers (gate
/// tests) bind `127.0.0.1:0` themselves, read back the OS-assigned port via
/// `TcpListener::local_addr()`, and avoid port collisions between parallel
/// test runs.
pub fn spawn_listener(listener: TcpListener, shared: SharedVideo) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        for conn in listener.incoming() {
            match conn {
                Ok(stream) => {
                    let shared = Arc::clone(&shared);
                    thread::spawn(move || handle_connection(stream, &shared));
                }
                Err(_) => continue,
            }
        }
    })
}

