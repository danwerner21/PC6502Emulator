//! The browser session: shows the video card's picture, plays the sound
//! card's audio, and sends the user's keyboard and mouse to the Multi-I/O
//! card's PS/2 ports and game controllers to the sound card's joystick ports.
//!
//! Served over plain HTTP on one port:
//!   * `/`      -- the viewer page (canvas + input capture)
//!   * `/frame` -- a 640x480 BMP snapshot of the VGA output
//!   * `/ws`    -- WebSocket. Server -> browser: binary messages whose first
//!                 byte is the type -- 1 = video frame, sent whenever the
//!                 picture changes (at most every `VIDEO_INTERVAL`); 2 =
//!                 audio, about every 20 ms.
//!                 Browser -> server: binary messages are raw PS/2 set-2
//!                 scancode bytes; text messages `M <dx> <dy> <buttons>`
//!                 are mouse motion (screen sense, +dy down) and buttons,
//!                 `J <port> <pressed>` the buttons held on joystick 0/1.
//!
//! Frame message (binary, little-endian):
//!   `u8 1, u16 width (640), u16 height (192), u8 flags (bit 0 = scanline
//!   emulation), 16 x RGB palette (48 bytes), width*height pixel bytes`
//! where each pixel is a palette index 0-15, or 16 for the black border.
//! The browser expands it exactly as the card's VGA output does: 48 black
//! lines above and below, each source line drawn twice
//! (`video::Frame::to_rgb` is the reference implementation).
//!
//! Audio message: `u8 2, u32 sample rate, interleaved stereo i16 samples`
//! (left, right). The browser schedules each chunk right after the last.
//!
//! Concurrency: the CPU thread owns the real `VideoCard` and, at emulated
//! frame boundaries, copies it into `SharedVideo` when it changed. Each
//! connection renders from its own copy. Input flows back over an `mpsc`
//! channel that `Machine::run_with_video` drains.
//!
//! Each WebSocket gets two `tungstenite::WebSocket` wrappers over
//! `try_clone()`d halves of the same TCP stream: a dedicated thread does a
//! plain blocking `read()` loop on one (a read timeout on a shared socket
//! desyncs tungstenite's frame parser the first time it fires mid-frame,
//! which once looked exactly like "keyboard input doesn't work"), while
//! the connection thread pushes frames on the other.

use crate::sound::SAMPLE_RATE;
use crate::video::{Frame, VideoCard, SRC_H, SRC_W};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use tungstenite::handshake::derive_accept_key;
use tungstenite::protocol::Role;
use tungstenite::{Message, WebSocket};

/// Shared snapshot of video card state. The CPU thread
/// (`emulator::run_with_video`) writes it; server threads only read it.
pub type SharedVideo = Arc<Mutex<VideoCard>>;

/// Input from the browser session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostInput {
    /// One raw PS/2 set-2 byte (make/break/E0 sequences already encoded).
    Key(u8),
    /// Relative mouse motion (screen sense: +dy is down) and buttons
    /// (bit 0 left, bit 1 right, bit 2 middle).
    Mouse { dx: i32, dy: i32, buttons: u8 },
    /// Buttons held on sound-card joystick `port` (0 or 1): bit 0 up,
    /// 1 down, 2 left, 3 right, 4 fire A, 5 fire B; 1 = pressed.
    Joystick { port: u8, pressed: u8 },
}

/// Size of the `/frame` snapshot: the card's full VGA output.
pub const FRAME_W: usize = Frame::VGA_W;
pub const FRAME_H: usize = Frame::VGA_H;

/// Fastest a connection is sent new frames (~30 fps).
const VIDEO_INTERVAL: Duration = Duration::from_millis(33);

/// How often a connection's push loop looks for new audio and frames.
const POLL_INTERVAL: Duration = Duration::from_millis(10);

/// First byte of each server -> browser binary message.
pub const MSG_VIDEO: u8 = 1;
pub const MSG_AUDIO: u8 = 2;

/// Bytes before the pixel data in a WS frame message.
pub const WS_HEADER_LEN: usize = 1 + 5 + 48;

/// Audio chunks kept for connections to pick up (about 1 s).
const AUDIO_KEEP: usize = 50;

/// Recent audio from the sound card, as ready-to-send WS messages. The CPU
/// thread pushes; each connection sends every chunk it has not sent yet,
/// starting from the newest one when it connects.
#[derive(Default)]
pub struct AudioQueue {
    next_seq: u64,
    chunks: VecDeque<Arc<Vec<u8>>>,
}

pub type SharedAudio = Arc<Mutex<AudioQueue>>;

impl AudioQueue {
    /// Queue interleaved stereo samples at `SAMPLE_RATE`.
    pub fn push(&mut self, samples: &[i16]) {
        self.chunks.push_back(Arc::new(encode_ws_audio(samples)));
        self.next_seq += 1;
        while self.chunks.len() > AUDIO_KEEP {
            self.chunks.pop_front();
        }
    }

    /// Sequence number the next pushed chunk will get.
    pub fn next_seq(&self) -> u64 {
        self.next_seq
    }

    /// Chunks numbered `seq` and later that are still kept.
    pub fn since(&self, seq: u64) -> Vec<Arc<Vec<u8>>> {
        let first = self.next_seq - self.chunks.len() as u64;
        let skip = seq.saturating_sub(first) as usize;
        self.chunks.iter().skip(skip).cloned().collect()
    }
}

/// Binary WS audio message (format in the module doc).
pub fn encode_ws_audio(samples: &[i16]) -> Vec<u8> {
    let mut msg = Vec::with_capacity(5 + samples.len() * 2);
    msg.push(MSG_AUDIO);
    msg.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    for s in samples {
        msg.extend_from_slice(&s.to_le_bytes());
    }
    msg
}

/// Decode the card's current picture to RGB24, `FRAME_W` x `FRAME_H`,
/// row-major, top to bottom.
pub fn decode_frame(video: &VideoCard) -> Vec<u8> {
    video.render().to_rgb()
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

/// Binary WS frame message (format in the module doc).
pub fn encode_ws_frame(frame: &Frame) -> Vec<u8> {
    let mut msg = Vec::with_capacity(WS_HEADER_LEN + frame.pixels.len());
    msg.push(MSG_VIDEO);
    msg.extend_from_slice(&(SRC_W as u16).to_le_bytes());
    msg.extend_from_slice(&(SRC_H as u16).to_le_bytes());
    msg.push(frame.scanlines as u8);
    for rgb in frame.palette.iter() {
        msg.extend_from_slice(rgb);
    }
    msg.extend_from_slice(&frame.pixels);
    msg
}

/// Parse a text input message: `M <dx> <dy> <buttons>` (mouse) or
/// `J <port> <pressed>` (joystick).
fn parse_text_input(s: &str) -> Option<HostInput> {
    let mut it = s.split_whitespace();
    let ev = match it.next()? {
        "M" => {
            let dx = it.next()?.parse().ok()?;
            let dy = it.next()?.parse().ok()?;
            let buttons = it.next()?.parse().ok()?;
            HostInput::Mouse { dx, dy, buttons }
        }
        "J" => {
            let port: u8 = it.next()?.parse().ok()?;
            let pressed: u8 = it.next()?.parse().ok()?;
            if port > 1 {
                return None;
            }
            HostInput::Joystick { port, pressed: pressed & 0x3F }
        }
        _ => return None,
    };
    if it.next().is_some() {
        return None;
    }
    Some(ev)
}

const VIEWER_HTML: &str = r##"<!doctype html>
<html>
<head>
<meta charset="utf-8">
<title>PC6502</title>
<style>
  html, body { margin: 0; background: #111; color: #aaa; font-family: monospace; }
  .wrap { display: flex; flex-direction: column; align-items: center; padding: 10px; }
  canvas { image-rendering: pixelated; width: min(96vw, calc((100vh - 70px) * 4 / 3)); aspect-ratio: 4 / 3;
           background: #000; outline: 1px solid #333; cursor: crosshair; }
  .bar { margin-top: 8px; font-size: 13px; }
</style>
</head>
<body>
<div class="wrap">
<canvas id="c" width="640" height="480"></canvas>
<div class="bar"><span id="status">connecting...</span> &middot; keys go to the PS/2 keyboard while this page has focus &middot; click to turn sound on &middot; double-click the screen to capture the mouse (Esc releases it)</div>
</div>
<script>
  const canvas = document.getElementById('c');
  const ctx = canvas.getContext('2d');
  const img = ctx.createImageData(640, 480);
  for (let i = 3; i < img.data.length; i += 4) img.data[i] = 255;
  const statusEl = document.getElementById('status');
  let ws = null;

  // KeyboardEvent.code (physical key) -> PS/2 scan code set 2 make code.
  // Shift state is not computed here: Shift keys are sent as their own
  // make/break codes and the BIOS keyboard decoder tracks them, exactly as
  // with a real keyboard.
  const SC = {
    Escape:[0x76], F1:[0x05], F2:[0x06], F3:[0x04], F4:[0x0C], F5:[0x03], F6:[0x0B], F7:[0x83],
    F8:[0x0A], F9:[0x01], F10:[0x09], F11:[0x78], F12:[0x07], ScrollLock:[0x7E],
    Backquote:[0x0E], Digit1:[0x16], Digit2:[0x1E], Digit3:[0x26], Digit4:[0x25], Digit5:[0x2E],
    Digit6:[0x36], Digit7:[0x3D], Digit8:[0x3E], Digit9:[0x46], Digit0:[0x45], Minus:[0x4E],
    Equal:[0x55], Backspace:[0x66],
    Tab:[0x0D], KeyQ:[0x15], KeyW:[0x1D], KeyE:[0x24], KeyR:[0x2D], KeyT:[0x2C], KeyY:[0x35],
    KeyU:[0x3C], KeyI:[0x43], KeyO:[0x44], KeyP:[0x4D], BracketLeft:[0x54], BracketRight:[0x5B],
    Backslash:[0x5D],
    CapsLock:[0x58], KeyA:[0x1C], KeyS:[0x1B], KeyD:[0x23], KeyF:[0x2B], KeyG:[0x34], KeyH:[0x33],
    KeyJ:[0x3B], KeyK:[0x42], KeyL:[0x4B], Semicolon:[0x4C], Quote:[0x52], Enter:[0x5A],
    ShiftLeft:[0x12], IntlBackslash:[0x61], KeyZ:[0x1A], KeyX:[0x22], KeyC:[0x21], KeyV:[0x2A],
    KeyB:[0x32], KeyN:[0x31], KeyM:[0x3A], Comma:[0x41], Period:[0x49], Slash:[0x4A],
    ShiftRight:[0x59],
    ControlLeft:[0x14], MetaLeft:[0xE0,0x1F], AltLeft:[0x11], Space:[0x29], AltRight:[0xE0,0x11],
    MetaRight:[0xE0,0x27], ContextMenu:[0xE0,0x2F], ControlRight:[0xE0,0x14],
    Insert:[0xE0,0x70], Home:[0xE0,0x6C], PageUp:[0xE0,0x7D], Delete:[0xE0,0x71],
    End:[0xE0,0x69], PageDown:[0xE0,0x7A],
    ArrowUp:[0xE0,0x75], ArrowLeft:[0xE0,0x6B], ArrowDown:[0xE0,0x72], ArrowRight:[0xE0,0x74],
    NumLock:[0x77], NumpadDivide:[0xE0,0x4A], NumpadMultiply:[0x7C], NumpadSubtract:[0x7B],
    NumpadAdd:[0x79], NumpadEnter:[0xE0,0x5A], NumpadDecimal:[0x71], Numpad0:[0x70],
    Numpad1:[0x69], Numpad2:[0x72], Numpad3:[0x7A], Numpad4:[0x6B], Numpad5:[0x73],
    Numpad6:[0x74], Numpad7:[0x6C], Numpad8:[0x75], Numpad9:[0x7D],
  };
  const held = new Map();
  function open() { return ws && ws.readyState === WebSocket.OPEN; }
  function sendKeys(bytes) { if (open()) ws.send(new Uint8Array(bytes)); }
  function breakOf(make) { return make[0] === 0xE0 ? [0xE0, 0xF0, make[1]] : [0xF0, make[0]]; }
  window.addEventListener('keydown', (ev) => {
    const make = SC[ev.code];
    if (!make) return;
    ev.preventDefault();
    held.set(ev.code, make);
    sendKeys(make); // auto-repeat resends the make code, like typematic
  });
  window.addEventListener('keyup', (ev) => {
    const make = SC[ev.code];
    if (!make) return;
    ev.preventDefault();
    held.delete(ev.code);
    sendKeys(breakOf(make));
  });
  // Losing focus while a key is down would leave it stuck down in the guest.
  window.addEventListener('blur', () => {
    for (const make of held.values()) sendKeys(breakOf(make));
    held.clear();
  });

  // Mouse: relative motion while the pointer is captured.
  let mdx = 0, mdy = 0, mbtn = 0, mdirty = false;
  function locked() { return document.pointerLockElement === canvas; }
  canvas.addEventListener('dblclick', () => canvas.requestPointerLock());
  document.addEventListener('mousemove', (ev) => {
    if (!locked()) return;
    mdx += ev.movementX; mdy += ev.movementY; mdirty = true;
  });
  function buttons(ev) { if (!locked()) return; mbtn = ev.buttons & 7; mdirty = true; }
  document.addEventListener('mousedown', buttons);
  document.addEventListener('mouseup', buttons);
  document.addEventListener('pointerlockchange', () => {
    if (!locked() && mbtn) { mbtn = 0; mdirty = true; }
    showStatus();
  });
  setInterval(() => {
    if (!mdirty || !open()) return;
    ws.send('M ' + mdx + ' ' + mdy + ' ' + mbtn);
    mdx = 0; mdy = 0; mdirty = false;
  }, 20);

  const R = new Uint8Array(17), G = new Uint8Array(17), B = new Uint8Array(17);
  function draw(buf) {
    const dv = new DataView(buf);
    const w = dv.getUint16(1, true), h = dv.getUint16(3, true);
    const scan = dv.getUint8(5) & 1;
    const pal = new Uint8Array(buf, 6, 48);
    for (let i = 0; i < 16; i++) { R[i] = pal[i * 3]; G[i] = pal[i * 3 + 1]; B[i] = pal[i * 3 + 2]; }
    const px = new Uint8Array(buf, 54, w * h);
    const d = img.data;
    for (let sy = 0; sy < h; sy++) {
      let o0 = (48 + sy * 2) * 640 * 4, o1 = o0 + 640 * 4, s = sy * w;
      for (let x = 0; x < w; x++, s++, o0 += 4, o1 += 4) {
        const i = px[s], r = R[i], g = G[i], b = B[i];
        d[o0] = r; d[o0 + 1] = g; d[o0 + 2] = b;
        if (scan) { d[o1] = 0; d[o1 + 1] = 0; d[o1 + 2] = 0; }
        else { d[o1] = r; d[o1 + 1] = g; d[o1 + 2] = b; }
      }
    }
    ctx.putImageData(img, 0, 0);
  }

  // Sound: chunks of interleaved stereo i16, each scheduled right after
  // the previous one. Browsers only start audio after a click or key.
  let actx = null, playAt = 0;
  function startAudio() {
    if (!actx) {
      const AC = window.AudioContext || window.webkitAudioContext;
      if (!AC) return;
      actx = new AC();
      actx.onstatechange = showStatus;
    }
    if (actx.state !== 'running') actx.resume();
  }
  window.addEventListener('keydown', startAudio);
  window.addEventListener('pointerdown', startAudio);
  function play(buf) {
    if (!actx || actx.state !== 'running') return;
    const dv = new DataView(buf);
    const rate = dv.getUint32(1, true);
    const n = (buf.byteLength - 5) >> 2;
    if (n <= 0) return;
    const now = actx.currentTime;
    if (playAt < now + 0.02) playAt = now + 0.08;  // underrun: rebuild a small lead
    else if (playAt > now + 0.5) return;           // too far ahead: drop to catch up
    const ab = actx.createBuffer(2, n, rate);
    const L = ab.getChannelData(0), Rt = ab.getChannelData(1);
    for (let i = 0, o = 5; i < n; i++, o += 4) {
      L[i] = dv.getInt16(o, true) / 32768;
      Rt[i] = dv.getInt16(o + 2, true) / 32768;
    }
    const src = actx.createBufferSource();
    src.buffer = ab;
    src.connect(actx.destination);
    src.start(playAt);
    playAt += n / rate;
  }

  // Game controllers -> the sound card's joystick ports (first two pads).
  // Bits: 0 up, 1 down, 2 left, 3 right, 4 fire A, 5 fire B.
  const joySent = [0, 0];
  setInterval(() => {
    let pads = [];
    try { pads = navigator.getGamepads ? navigator.getGamepads() : []; } catch (e) { return; }
    for (let p = 0; p < 2; p++) {
      const g = pads[p];
      let v = 0;
      if (g) {
        const ax = g.axes[0] || 0, ay = g.axes[1] || 0;
        const b = (i) => g.buttons[i] && g.buttons[i].pressed;
        if (ay < -0.5 || b(12)) v |= 1;
        if (ay > 0.5 || b(13)) v |= 2;
        if (ax < -0.5 || b(14)) v |= 4;
        if (ax > 0.5 || b(15)) v |= 8;
        if (b(0)) v |= 16;
        if (b(1)) v |= 32;
      }
      if (v !== joySent[p] && open()) { ws.send('J ' + p + ' ' + v); joySent[p] = v; }
    }
  }, 20);

  let connected = false;
  function showStatus() {
    statusEl.textContent = (connected ? 'connected' : 'disconnected, retrying...') +
      (actx && actx.state === 'running' ? ' · sound on' : ' · sound off') +
      (locked() ? ' · mouse captured' : '');
  }
  function connect() {
    ws = new WebSocket((location.protocol === 'https:' ? 'wss://' : 'ws://') + location.host + '/ws');
    ws.binaryType = 'arraybuffer';
    ws.onopen = () => { connected = true; showStatus(); };
    ws.onclose = () => { connected = false; showStatus(); setTimeout(connect, 1000); };
    ws.onerror = () => { ws.close(); };
    ws.onmessage = (ev) => {
      if (!(ev.data instanceof ArrayBuffer) || ev.data.byteLength < 1) return;
      const type = new Uint8Array(ev.data, 0, 1)[0];
      if (type === 1) draw(ev.data);
      else if (type === 2) play(ev.data);
    };
  }
  connect();
</script>
</body>
</html>
"##;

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
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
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
/// handles of the same accepted connection -- one for the frame-push loop,
/// one for the dedicated blocking-read input loop.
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

/// A copy of the shared card if it changed since `last_gen`.
fn changed_snapshot(shared: &SharedVideo, last_gen: &mut Option<u64>) -> Option<VideoCard> {
    let video = shared.lock().unwrap();
    let gen = video.generation();
    if *last_gen == Some(gen) {
        return None;
    }
    *last_gen = Some(gen);
    Some(video.clone())
}

fn handle_connection(mut stream: TcpStream, shared: &SharedVideo, audio: &SharedAudio, input_tx: Sender<HostInput>) {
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

        // Dedicated blocking-read thread (no timeout -- see the module
        // doc): forwards keyboard bytes and mouse messages to the CPU loop.
        // Ends when the connection closes or the CPU loop is gone, and
        // tells the push loop below to stop.
        let closed = Arc::new(AtomicBool::new(false));
        let closed_by_reader = Arc::clone(&closed);
        thread::spawn(move || {
            'rx: loop {
                match read_ws.read() {
                    Ok(Message::Binary(bytes)) => {
                        for b in bytes.iter().copied() {
                            if input_tx.send(HostInput::Key(b)).is_err() {
                                break 'rx;
                            }
                        }
                    }
                    Ok(Message::Text(text)) => {
                        if let Some(ev) = parse_text_input(text.as_str()) {
                            if input_tx.send(ev).is_err() {
                                break 'rx;
                            }
                        }
                    }
                    Ok(Message::Close(_)) | Err(_) => break 'rx,
                    Ok(_) => {} // ping/pong/raw frame
                }
            }
            closed_by_reader.store(true, Ordering::Relaxed);
        });

        // Push new audio as it arrives, and a frame whenever the picture
        // changed (at most every VIDEO_INTERVAL).
        let mut last_gen = None;
        let mut audio_seq = audio.lock().unwrap().next_seq();
        let mut last_video: Option<Instant> = None;
        'push: while !closed.load(Ordering::Relaxed) {
            let chunks = {
                let q = audio.lock().unwrap();
                let chunks = q.since(audio_seq);
                audio_seq = q.next_seq();
                chunks
            };
            for chunk in chunks {
                if write_ws.write(Message::Binary(chunk.as_slice().to_vec().into())).is_err() {
                    break 'push;
                }
            }
            if last_video.map_or(true, |t| t.elapsed() >= VIDEO_INTERVAL) {
                if let Some(card) = changed_snapshot(shared, &mut last_gen) {
                    let msg = encode_ws_frame(&card.render());
                    if write_ws.write(Message::Binary(msg.into())).is_err() {
                        break;
                    }
                    last_video = Some(Instant::now());
                }
            }
            if write_ws.flush().is_err() {
                break;
            }
            thread::sleep(POLL_INTERVAL);
        }
        return;
    }

    match req.path.as_str() {
        "/frame" => {
            let card = shared.lock().unwrap().clone();
            let bmp = encode_bmp(FRAME_W, FRAME_H, &decode_frame(&card));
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
/// serves `/`, `/frame`, and `/ws` from `shared`, relaying browser input to
/// `input_tx`. Returns once bound (so a busy/invalid address fails
/// synchronously); the accept loop itself runs on the returned thread.
pub fn spawn(
    addr: &str,
    shared: SharedVideo,
    audio: SharedAudio,
    input_tx: Sender<HostInput>,
) -> std::io::Result<thread::JoinHandle<()>> {
    let listener = TcpListener::bind(addr)?;
    Ok(spawn_listener(listener, shared, audio, input_tx))
}

/// Like `spawn`, but takes an already-bound listener -- lets callers (gate
/// tests) bind `127.0.0.1:0` themselves, read back the OS-assigned port via
/// `TcpListener::local_addr()`, and avoid port collisions between parallel
/// test runs.
pub fn spawn_listener(
    listener: TcpListener,
    shared: SharedVideo,
    audio: SharedAudio,
    input_tx: Sender<HostInput>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        for conn in listener.incoming() {
            match conn {
                Ok(stream) => {
                    let shared = Arc::clone(&shared);
                    let audio = Arc::clone(&audio);
                    let input_tx = input_tx.clone();
                    thread::spawn(move || handle_connection(stream, &shared, &audio, input_tx));
                }
                Err(_) => continue,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_input_messages_parse() {
        assert_eq!(parse_text_input("M -3 4 1"), Some(HostInput::Mouse { dx: -3, dy: 4, buttons: 1 }));
        assert_eq!(parse_text_input("M 1 2"), None);
        assert_eq!(parse_text_input("X 1 2 3"), None);
        assert_eq!(parse_text_input("J 1 17"), Some(HostInput::Joystick { port: 1, pressed: 17 }));
        assert_eq!(parse_text_input("J 2 1"), None);
    }

    #[test]
    fn audio_queue_hands_each_chunk_out_once_and_keeps_a_bounded_backlog() {
        let mut q = AudioQueue::default();
        let start = q.next_seq();
        q.push(&[1, -1]);
        q.push(&[2, -2]);
        let got = q.since(start);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0][0], MSG_AUDIO);
        assert_eq!(u32::from_le_bytes(got[0][1..5].try_into().unwrap()), SAMPLE_RATE);
        assert_eq!(&got[1][5..], &[2, 0, 0xFE, 0xFF]);
        assert!(q.since(q.next_seq()).is_empty());
        for _ in 0..200 {
            q.push(&[0, 0]);
        }
        assert_eq!(q.since(start).len(), AUDIO_KEEP, "a slow reader skips to what is kept");
    }
}
