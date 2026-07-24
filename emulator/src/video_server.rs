//! Human-facing video output and keyboard input: decode `VideoCard` state
//! into pixels and serve them over plain HTTP (`/frame`, a BMP snapshot)
//! and WebSocket (`/ws`) to a browser `<canvas>`; the same `/ws` connection
//! carries real keystrokes back from the browser as raw PS/2 (Scan Code
//! Set 2) scancode bytes (pe-ke69).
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
//! ever locks long enough to clone the latest snapshot back out. Keyboard
//! input flows the other direction through an `mpsc` channel (mirroring
//! `emulator::spawn_stdin_reader`'s existing external-input-source pattern,
//! not `SharedVideo`'s mutex-snapshot one, since this is a byte-stream
//! hand-off, not a periodic state snapshot): each WS connection's reader
//! thread gets a cloned `Sender<u8>` and forwards every scancode byte the
//! browser sends; `Machine::run_with_video` holds the one `Receiver<u8>`
//! and drains it into the Multi-I/O keyboard controller every CPU tick.
//!
//! A WebSocket connection is bidirectional here, so the single
//! `tungstenite::WebSocket` used by the M8-era push-only implementation no
//! longer fits: reading incoming scancode messages on the same thread that
//! also does a timed frame-write loop would need a read timeout, and this
//! project already hit a confirmed tungstenite 0.29 bug where the first
//! time a read timeout fires mid-frame, `WebSocket::read()` never surfaces
//! a client message again for the rest of that connection's life (severe
//! enough to look like "keyboard input doesn't work" across several past
//! sessions). The fix -- proven out before, reapplied here since that
//! history no longer exists in this repo after the 2026-07-19 rollback --
//! is to `try_clone()` the accepted `TcpStream` and wrap each half in its
//! own `WebSocket`: a dedicated thread does a plain *blocking* `read()`
//! loop on one clone (the proven-safe mode, no timeout at all), while the
//! original per-connection thread keeps its unmodified timed frame-send
//! loop on the other clone. `Message::write`'s internal write never needs
//! to read, so the two clones never fight over incoming bytes.

use crate::video::{VideoCard, TEXT_BANK, TEXT_CHAR_BASE, TEXT_COLOR_BASE};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::Sender;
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
<p style="font-size:0.85em;color:#888;">Click the page, then type -- keystrokes go to the running program's PS/2 keyboard.</p>
<script>
  const canvas = document.getElementById('c');
  const ctx = canvas.getContext('2d');
  const status = document.getElementById('status');
  let ws = null;

  // Physical-key (KeyboardEvent.code, layout-independent) -> raw PS/2 Scan
  // Code Set 2 make-code bytes. Verified against bios_multi.asm's own
  // KBD_MAPSTD/KBD_MAPSHIFT/KBD_MAPEXT tables byte-for-byte (not assumed
  // from a textbook reference) -- it happens to match standard Set 2
  // exactly, but that was confirmed, not presumed. Shift state is NOT
  // computed here: ShiftLeft/ShiftRight are sent as their own make/break
  // events like any other key, and firmware's own KBD_DEC6 tracks the
  // modifier and chooses KBD_MAPSTD vs KBD_MAPSHIFT -- exactly what real
  // hardware does, and the only way this stays a hardware-accurate
  // controller model rather than a client-side shortcut.
  const SCANCODE = {
    Backquote:[0x0E], Digit1:[0x16], Digit2:[0x1E], Digit3:[0x26], Digit4:[0x25], Digit5:[0x2E],
    Digit6:[0x36], Digit7:[0x3D], Digit8:[0x3E], Digit9:[0x46], Digit0:[0x45], Minus:[0x4E], Equal:[0x55],
    Backspace:[0x66], Tab:[0x0D], KeyQ:[0x15], KeyW:[0x1D], KeyE:[0x24], KeyR:[0x2D], KeyT:[0x2C], KeyY:[0x35],
    KeyU:[0x3C], KeyI:[0x43], KeyO:[0x44], KeyP:[0x4D], BracketLeft:[0x54], BracketRight:[0x5B],
    Backslash:[0x5D], CapsLock:[0x58], KeyA:[0x1C], KeyS:[0x1B], KeyD:[0x23], KeyF:[0x2B], KeyG:[0x34],
    KeyH:[0x33], KeyJ:[0x3B], KeyK:[0x42], KeyL:[0x4B], Semicolon:[0x4C], Quote:[0x52], Enter:[0x5A],
    ShiftLeft:[0x12], KeyZ:[0x1A], KeyX:[0x22], KeyC:[0x21], KeyV:[0x2A], KeyB:[0x32], KeyN:[0x31],
    KeyM:[0x3A], Comma:[0x41], Period:[0x49], Slash:[0x4A], ShiftRight:[0x59], ControlLeft:[0x14],
    AltLeft:[0x11], Space:[0x29], AltRight:[0xE0,0x11], ControlRight:[0xE0,0x14], Escape:[0x76],
    ArrowUp:[0xE0,0x75], ArrowDown:[0xE0,0x72], ArrowLeft:[0xE0,0x6B], ArrowRight:[0xE0,0x74],
  };
  function breakBytes(make) {
    return (make.length === 2 && make[0] === 0xE0) ? [0xE0, 0xF0, make[1]] : [0xF0, make[0]];
  }
  function sendScancode(bytes) {
    if (ws && ws.readyState === WebSocket.OPEN) ws.send(new Uint8Array(bytes));
  }
  window.addEventListener('keydown', (ev) => {
    const make = SCANCODE[ev.code];
    if (!make) return;
    ev.preventDefault();
    sendScancode(make); // real keyboards resend the make code on repeat too
  });
  window.addEventListener('keyup', (ev) => {
    const make = SCANCODE[ev.code];
    if (!make) return;
    ev.preventDefault();
    sendScancode(breakBytes(make));
  });

  function connect() {
    ws = new WebSocket((location.protocol === 'https:' ? 'wss://' : 'ws://') + location.host + '/ws');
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
///
/// Returns two independent `WebSocket` wrappers over two `try_clone()`d
/// handles of the same accepted connection -- one for the caller's
/// timed-write frame loop, one for a dedicated blocking-read scancode loop.
/// See the module doc for why a single shared `WebSocket` doesn't work here.
fn upgrade_to_websocket(
    mut stream: TcpStream,
    req: &Request,
) -> std::io::Result<(WebSocket<TcpStream>, WebSocket<TcpStream>)> {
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
    let read_half = stream.try_clone()?;
    let write_ws = WebSocket::from_raw_socket(stream, Role::Server, None);
    let read_ws = WebSocket::from_raw_socket(read_half, Role::Server, None);
    Ok((write_ws, read_ws))
}

fn is_websocket_upgrade(req: &Request) -> bool {
    req.headers.get("upgrade").map(|v| v.eq_ignore_ascii_case("websocket")).unwrap_or(false)
}

fn handle_connection(mut stream: TcpStream, shared: &SharedVideo, kbd_tx: Sender<u8>) {
    let _ = stream.set_nodelay(true);
    let req = match read_request(&mut stream) {
        Ok(r) => r,
        Err(_) => return,
    };

    if req.path == "/ws" && is_websocket_upgrade(&req) {
        let (mut write_ws, mut read_ws) = match upgrade_to_websocket(stream, &req) {
            Ok(pair) => pair,
            Err(_) => return,
        };

        // Dedicated blocking-read thread: forwards every byte of each
        // incoming binary message (raw PS/2 scancode bytes, already
        // make/break/E0-encoded by the browser JS) to the CPU loop via
        // `kbd_tx`. Deliberately a plain blocking `read()` with no timeout
        // -- see the module doc: a short read timeout on a shared socket
        // permanently desyncs tungstenite's frame parser the first time it
        // fires mid-frame. Ends when the connection closes or `kbd_tx`'s
        // receiver (the CPU loop) is gone.
        thread::spawn(move || loop {
            match read_ws.read() {
                Ok(Message::Binary(bytes)) => {
                    for b in bytes.iter().copied() {
                        if kbd_tx.send(b).is_err() {
                            return;
                        }
                    }
                }
                Ok(Message::Close(_)) | Err(_) => return,
                Ok(_) => {} // text/ping/pong/frame -- ignore (pong auto-replies happen inside read())
            }
        });

        // Unmodified timed frame-push loop, now on the write-only clone. A
        // write error (client gone) ends the loop; the reader thread above
        // notices independently once its own clone sees the same closed
        // connection.
        loop {
            let frame = {
                let video = shared.lock().unwrap();
                encode_ws_frame(&video)
            };
            if write_ws.write(Message::Binary(frame.into())).is_err() {
                break;
            }
            if write_ws.flush().is_err() {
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
/// serves `/`, `/frame`, and `/ws` from `shared`, relaying `/ws`-received
/// scancode bytes to `kbd_tx`. Returns once bound (so a busy/invalid
/// address fails synchronously); the accept loop itself runs on the
/// returned thread.
pub fn spawn(addr: &str, shared: SharedVideo, kbd_tx: Sender<u8>) -> std::io::Result<thread::JoinHandle<()>> {
    let listener = TcpListener::bind(addr)?;
    Ok(spawn_listener(listener, shared, kbd_tx))
}

/// Like `spawn`, but takes an already-bound listener -- lets callers (gate
/// tests) bind `127.0.0.1:0` themselves, read back the OS-assigned port via
/// `TcpListener::local_addr()`, and avoid port collisions between parallel
/// test runs.
pub fn spawn_listener(listener: TcpListener, shared: SharedVideo, kbd_tx: Sender<u8>) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        for conn in listener.incoming() {
            match conn {
                Ok(stream) => {
                    let shared = Arc::clone(&shared);
                    let kbd_tx = kbd_tx.clone();
                    thread::spawn(move || handle_connection(stream, &shared, kbd_tx));
                }
                Err(_) => continue,
            }
        }
    })
}

