//! Demo 83: Surface — the retained Kitty graphics image primitive
//!
//! [`SurfaceRenderable`] shows a pixel image through the Kitty graphics
//! protocol. On a terminal that draws Unicode placeholder cells (kitty, or
//! `GenTerm` 0.4.53 and later), or under tmux, it is a virtual placement: a
//! rect of terminal cells reserved for the image, addressed by U+10EEEE
//! placeholder characters. Elsewhere, `GenTerm` before 0.4.53 included, it is
//! a direct placement: the PNG transfers once and one cursor-addressed `a=p`
//! command places it. This demo builds a small PNG
//! with no image crate — a hand-rolled encoder writes `IHDR`, one
//! uncompressed (stored) `IDAT` deflate block, and `IEND` — and shows it
//! inside a [`BoxRenderable`] titled "Surface", with a line underneath
//! stating the capability verdict: whether this terminal actually draws the
//! picture, and with which placement, or only reserves the rect. Off Kitty,
//! the rect is real (children still occupy layout) but nothing is drawn into
//! it — sixel and iTerm2 rect ownership are Phase 21, not this demo.
//!
//! `--headless` (without `--headless-dump-json`) also renders the scene
//! under a `GenTerm` (before 0.4.53), a kitty, and a tmux capability profile
//! and checks the bytes: `GenTerm` gets a transfer plus one `a=p` placement
//! and no placeholder cells; kitty and tmux get the virtual placement; a move
//! places again with one command and no transfer; a resize places again; an
//! unchanged frame sends nothing. A failed check exits non-zero.
//!
//! Run with: cargo run --example `83_surface`

use std::fmt;
use std::io::{self, Read};

use cellblit as opentui;
use opentui::ansi::AnsiWriter;
use opentui::retained::{
    BoxBorderStyle, BoxRenderable, BoxWidgetOptions, CliRenderer, PixelSource, Renderable,
    RenderableOptions, SurfaceOptions, SurfacePlacement, SurfaceRenderable, TextRenderable,
    create_headless_renderer,
};
use opentui::terminal::graphics::{ImageId, ImageIdError, Transport, kitty_virtual};
use opentui::terminal::{Capabilities, enable_raw_mode, terminal_size};
use opentui::{GraphemePool, OptimizedBuffer, Rgba};

const HELP_TEXT: &str = "83_surface - retained SurfaceRenderable (Kitty graphics) demo

USAGE:
    83_surface [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1); on the
                            interactive path, render N frames and exit
                            without waiting for a key (real detection)
";

#[derive(Clone, Debug)]
struct Config {
    headless: bool,
    headless_size: (u16, u16),
    headless_dump_json: bool,
    max_frames: Option<u64>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            headless: false,
            headless_size: (80, 24),
            headless_dump_json: false,
            max_frames: None,
        }
    }
}

const PNG_WIDTH: u32 = 64;
const PNG_HEIGHT: u32 = 32;

const BOX_LEFT: i32 = 2;
const BOX_TOP: i32 = 1;
const BOX_WIDTH: u32 = 30;
const BOX_HEIGHT: u32 = 10;

const SURFACE_LEFT: i32 = BOX_LEFT + 2;
const SURFACE_TOP: i32 = BOX_TOP + 2;
const SURFACE_WIDTH: u32 = 20;
const SURFACE_HEIGHT: u32 = 5;

const VERDICT_LEFT: i32 = 0;
const VERDICT_TOP: i32 = BOX_TOP + BOX_HEIGHT as i32;

/// Fixed rather than allocated, so the demo's headless JSON — and the
/// escape sequence a real terminal receives — always carry the same id.
const SURFACE_IMAGE_ID: u32 = 83;

fn main() -> io::Result<()> {
    let config = parse_args(std::env::args().skip(1))?;

    // `--headless-dump-json` implies non-interactive intent on its own — a
    // caller asking for the JSON snapshot never wants a raw-mode terminal —
    // so it is a second, independent trigger alongside `--headless`.
    if config.headless || config.headless_dump_json {
        return run_headless(&config);
    }

    run_interactive(&config)
}

/// The rect a [`SurfaceRenderable`] placed, in cells.
#[derive(Clone, Copy, Debug)]
struct Rect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

struct Scene {
    frame: BoxRenderable,
    verdict: TextRenderable,
    image_id: ImageId,
    rect: Rect,
}

/// The surface's renderable id, so a check can find it and move it.
const SURFACE_ID: &str = "surface";

/// Build the box, the surface inside it, and the verdict line below it.
/// `caps` decides only the verdict's wording — the tree is the same either
/// way, and it is [`SurfaceRenderable::emit_sideband`] that decides, from
/// the frame's real capabilities, whether anything transfers and with which
/// placement.
fn build_scene(caps: &Capabilities) -> Result<Scene, SceneError> {
    let png = build_png(PNG_WIDTH, PNG_HEIGHT).map_err(SceneError::Png)?;
    let image_id = ImageId::new(SURFACE_IMAGE_ID).map_err(SceneError::ImageId)?;

    let surface_options = SurfaceOptions::new(PixelSource::Png(png))
        .with_renderable(RenderableOptions {
            id: Some(SURFACE_ID.to_string()),
            left: SURFACE_LEFT,
            top: SURFACE_TOP,
            width: Some(SURFACE_WIDTH),
            height: Some(SURFACE_HEIGHT),
            ..Default::default()
        })
        .with_image_id(image_id)
        .with_transport(Transport::Direct);
    let surface = SurfaceRenderable::new(surface_options);

    let mut frame = BoxRenderable::new(
        "frame",
        RenderableOptions {
            left: BOX_LEFT,
            top: BOX_TOP,
            width: Some(BOX_WIDTH),
            height: Some(BOX_HEIGHT),
            ..Default::default()
        },
        BoxWidgetOptions {
            border: true,
            border_style: BoxBorderStyle::Single,
            border_color: Some(Rgba::WHITE),
            title: Some("Surface".to_string()),
            ..Default::default()
        },
    );
    frame.add(Box::new(surface));

    let verdict = TextRenderable::new(
        "verdict",
        verdict_text(caps, image_id.get()),
        RenderableOptions {
            left: VERDICT_LEFT,
            top: VERDICT_TOP,
            fg: Some(Rgba::WHITE),
            ..Default::default()
        },
    );

    Ok(Scene {
        frame,
        verdict,
        image_id,
        rect: Rect {
            x: SURFACE_LEFT.max(0) as u32,
            y: SURFACE_TOP.max(0) as u32,
            w: SURFACE_WIDTH,
            h: SURFACE_HEIGHT,
        },
    })
}

/// The capability verdict line: whether this frame's terminal draws the
/// picture, and with which placement, or only reserves the rect. The image
/// id is stated in both cases so an observer watching a live terminal can
/// match the placeholder grid to the escape sequence the terminal actually
/// received.
fn verdict_text(caps: &Capabilities, image_id: u32) -> String {
    if !caps.kitty_graphics {
        return format!(
            "kitty graphics: no \u{b7} image id {image_id} \u{b7} rect reserved, nothing drawn"
        );
    }
    let placement = match SurfacePlacement::Auto.resolve(caps) {
        SurfacePlacement::KittyDirect => "direct placement",
        _ => "virtual placement",
    };
    format!(
        "kitty graphics: yes \u{b7} image id {image_id} \u{b7} picture is live \u{b7} {placement}"
    )
}

#[derive(Debug)]
enum SceneError {
    Png(PngError),
    ImageId(ImageIdError),
}

impl fmt::Display for SceneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Png(err) => write!(f, "{err}"),
            Self::ImageId(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for SceneError {}

fn run_interactive(config: &Config) -> io::Result<()> {
    let (term_w, term_h) = terminal_size().unwrap_or((80, 24));
    let mut renderer = CliRenderer::with_terminal(u32::from(term_w), u32::from(term_h))?;
    // Render-once mode (`--max-frames N` without a headless flag): no raw
    // mode and no key wait, so a harness that owns the pane but not stdin
    // (GenTerm's `--run-count`) gets real detection, the emission,
    // and a clean exit that restores the terminal.
    let render_once = config.max_frames.is_some();
    let _raw_guard = if render_once {
        None
    } else {
        Some(enable_raw_mode()?)
    };

    // No terminal-backed capability getter exists on `CliRenderer` (only the
    // headless path exposes one, via `set_headless_capabilities`); detection
    // is otherwise env-based and side-effect free
    // (`Capabilities::detect`), so calling it here agrees with what
    // `render_frame`'s own capability detection sees.
    let caps = Capabilities::detect();
    let scene = build_scene(&caps).map_err(io::Error::other)?;

    renderer.root().add(Box::new(scene.frame));
    renderer.root().add(Box::new(scene.verdict));
    renderer.render_frame()?;

    if let Some(frames) = config.max_frames {
        for _ in 1..frames.max(1) {
            std::thread::sleep(std::time::Duration::from_millis(16));
            renderer.render_frame()?;
        }
        // Give the terminal one sampling interval to composite before the
        // renderer restores the screen on drop.
        std::thread::sleep(std::time::Duration::from_millis(250));
        return Ok(());
    }

    let mut key = [0u8; 1];
    loop {
        let n = io::stdin().read(&mut key)?;
        // Take terminal probe replies out of the wait: unfiltered, a reply
        // ends it before any key is pressed and its trailing bytes are typed
        // into the shell after teardown (upstream anomalyco/opentui #1034).
        let pressed = if n > 0 {
            renderer.filter_input(&key[..n])
        } else {
            renderer.take_pending_input()
        };
        if pressed.iter().any(|&b| b == b'q' || b == 0x1B || b == 0x03) {
            break;
        }
        // Sleep only after an empty read. A sleep per byte stretches the
        // startup probe replies (about 140 bytes from kitty) past the probe
        // deadline, and the late cursor report then reads as a key.
        if n == 0 {
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
    }
    Ok(())
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let frames = config.max_frames.unwrap_or(1).max(1);

    let mut renderer = create_headless_renderer(width, height);
    // The snapshot must not depend on the machine it runs on, so headless
    // mode forces kitty graphics on: the JSON's `kitty_graphics` proves the
    // emission path, never detection. The real verdict goes to stderr,
    // outside the snapshot, so a headless run under a GenTerm pane's
    // environment still exercises `Capabilities::detect`.
    let detected = Capabilities::detect();
    eprintln!(
        "detected kitty_graphics={} kitty_unicode_placeholders={} (headless forces the kitty profile for the snapshot)",
        detected.kitty_graphics, detected.kitty_unicode_placeholders
    );
    let caps = kitty_profile();
    renderer.set_headless_capabilities(caps.clone());

    let scene = build_scene(&caps).map_err(io::Error::other)?;
    let rect = scene.rect;
    let image_id = scene.image_id;
    renderer.root().add(Box::new(scene.frame));
    renderer.root().add(Box::new(scene.verdict));

    let mut before_len = 0usize;
    let mut after_len = 0usize;
    let mut placeholders = 0usize;

    for frame in 0..frames {
        {
            let buffer = renderer.render_frame_headless();
            if frame == frames - 1 {
                placeholders = count_placeholders(buffer, rect);
            }
        }
        if frame == 0 {
            // The transfer happens once, on the first frame a Kitty-capable
            // sink sees the surface; every later frame's sideband is empty
            // (`transmitted_surface_stays_silent_the_next_frame_but_keeps_drawing`
            // in tests/retained_surface.rs). Reading it back here, right
            // after that frame and nowhere else, is what locks the JSON.
            let sideband = renderer.take_headless_sideband();
            before_len = sideband.before_cells().len();
            after_len = sideband.after_cells().len();
        }
    }

    if config.headless_dump_json {
        println!(
            "{{\n  \"demo\": \"83_surface\",\n  \"size\": {{\"w\": {}, \"h\": {}}},\n  \"kitty_graphics\": {},\n  \"image_id\": {},\n  \"rect\": {{\"x\": {}, \"y\": {}, \"w\": {}, \"h\": {}}},\n  \"placeholders\": {},\n  \"sideband\": {{\"before_cells\": {}, \"after_cells\": {}}},\n  \"frames\": {}\n}}",
            width,
            height,
            caps.kitty_graphics,
            image_id.get(),
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            placeholders,
            before_len,
            after_len,
            frames,
        );
    } else {
        run_placement_checks()?;
    }

    Ok(())
}

/// kitty: Kitty graphics, and it draws Unicode placeholder cells.
fn kitty_profile() -> Capabilities {
    let mut caps = Capabilities::default();
    caps.kitty_graphics = true;
    caps.kitty_unicode_placeholders = true;
    caps
}

/// `GenTerm` before 0.4.53: Kitty graphics, but placeholder cells draw as
/// missing-glyph boxes, as `Capabilities::detect`
/// reports it. `GenTerm` 0.4.53 and later gets the kitty profile.
fn genterm_profile() -> Capabilities {
    let mut caps = kitty_profile();
    caps.kitty_unicode_placeholders = false;
    caps
}

/// `GenTerm` under tmux, which carries virtual placements but not direct ones.
fn tmux_profile() -> Capabilities {
    let mut caps = genterm_profile();
    caps.tmux = true;
    caps
}

/// A headless renderer showing the demo scene under `caps`.
fn scene_renderer(caps: &Capabilities) -> io::Result<(CliRenderer, Rect)> {
    let mut renderer = create_headless_renderer(80, 24);
    renderer.set_headless_capabilities(caps.clone());
    let scene = build_scene(caps).map_err(io::Error::other)?;
    let rect = scene.rect;
    renderer.root().add(Box::new(scene.frame));
    renderer.root().add(Box::new(scene.verdict));
    Ok((renderer, rect))
}

/// One rendered frame: the bytes before and after its cells, and the
/// placeholder cells inside `rect`.
struct FrameBytes {
    before: Vec<u8>,
    after: Vec<u8>,
    placeholders: usize,
}

impl FrameBytes {
    const fn is_empty(&self) -> bool {
        self.before.is_empty() && self.after.is_empty()
    }
}

fn render_frame_bytes(renderer: &mut CliRenderer, rect: Rect) -> FrameBytes {
    let placeholders = count_placeholders(renderer.render_frame_headless(), rect);
    let sideband = renderer.take_headless_sideband();
    FrameBytes {
        before: sideband.before_cells().to_vec(),
        after: sideband.after_cells().to_vec(),
        placeholders,
    }
}

fn count_matches(haystack: &[u8], needle: &[u8]) -> usize {
    haystack
        .windows(needle.len())
        .filter(|window| *window == needle)
        .count()
}

fn escaped(bytes: &[u8]) -> String {
    bytes.escape_ascii().to_string()
}

/// The first Kitty command's control data, up to and including its `;`.
fn first_control(bytes: &[u8]) -> &[u8] {
    bytes
        .iter()
        .position(|&b| b == b';')
        .map_or(bytes, |end| &bytes[..=end])
}

/// The direct placement command for the surface at (`left`, `top`), as the
/// encoder writes it: save the cursor, move to the cell, place, restore.
fn expected_place(left: i32, top: i32) -> Vec<u8> {
    format!(
        "\x1b[s\x1b[{};{}H\x1b_Gq=2,a=p,i={SURFACE_IMAGE_ID},p=1,x=0,y=0,w={PNG_WIDTH},h={PNG_HEIGHT},c={SURFACE_WIDTH},r={SURFACE_HEIGHT},C=1,z=-1073741824\x1b\\\x1b[u",
        top + 1,
        left + 1
    )
    .into_bytes()
}

/// Render the scene under the `GenTerm`, kitty, and tmux profiles and check
/// which placement each gets, printing the bytes. Returns an error naming
/// every failed check.
fn run_placement_checks() -> io::Result<()> {
    let mut failures: Vec<&str> = Vec::new();
    let cells = (SURFACE_WIDTH * SURFACE_HEIGHT) as usize;

    // GenTerm: a transfer with no placement, then one direct placement.
    let (mut genterm, rect) = scene_renderer(&genterm_profile())?;
    let first = render_frame_bytes(&mut genterm, rect);
    if count_matches(&first.before, b"a=t,f=100") != 1
        || first.before.windows(3).any(|w| w == b"U=1")
    {
        failures.push("genterm frame 1: one PNG transfer and no virtual placement");
    }
    if first.after != expected_place(SURFACE_LEFT, SURFACE_TOP) {
        failures.push("genterm frame 1: exactly one a=p placement at the surface's cell");
    }
    if first.placeholders != 0 {
        failures.push("genterm frame 1: no placeholder cells");
    }
    println!(
        "genterm frame 1: transfer {} bytes in {} commands, first control \"{}\"",
        first.before.len(),
        count_matches(&first.before, b"\x1b_G"),
        escaped(first_control(&first.before))
    );
    println!("genterm frame 1: after cells \"{}\"", escaped(&first.after));
    println!("genterm frame 1: placeholder cells {}", first.placeholders);

    // A move is one new placement and no transfer.
    let (moved_left, moved_top) = (SURFACE_LEFT + 3, SURFACE_TOP + 1);
    genterm
        .root()
        .find_descendant_mut(SURFACE_ID)
        .ok_or_else(|| io::Error::other("surface not found in the scene"))?
        .set_position(moved_left, moved_top);
    let moved = render_frame_bytes(&mut genterm, rect);
    if !moved.before.is_empty() || moved.after != expected_place(moved_left, moved_top) {
        failures.push("genterm move: one a=p placement and no transfer");
    }
    println!(
        "genterm move: before cells {} bytes, after cells \"{}\"",
        moved.before.len(),
        escaped(&moved.after)
    );

    // An unchanged frame sends nothing.
    let unchanged = render_frame_bytes(&mut genterm, rect);
    if !unchanged.is_empty() {
        failures.push("genterm unchanged frame: no bytes");
    }
    println!(
        "genterm unchanged frame: {} bytes",
        unchanged.before.len() + unchanged.after.len()
    );

    // A resize clears a real screen, so the placement is sent again; the
    // image is still held, so there is no transfer.
    genterm.resize(100, 30);
    let resized = render_frame_bytes(&mut genterm, rect);
    if !resized.before.is_empty() || resized.after != expected_place(moved_left, moved_top) {
        failures.push("genterm resize: one a=p placement and no transfer");
    }
    println!(
        "genterm resize: after cells \"{}\"",
        escaped(&resized.after)
    );

    // kitty and tmux: the virtual placement, unchanged.
    for (name, caps) in [("kitty", kitty_profile()), ("tmux", tmux_profile())] {
        let (mut renderer, rect) = scene_renderer(&caps)?;
        let frame = render_frame_bytes(&mut renderer, rect);
        let registration = format!(
            "\x1b_Ga=p,U=1,i={SURFACE_IMAGE_ID},c={SURFACE_WIDTH},r={SURFACE_HEIGHT},q=2\x1b\\"
        );
        let virtual_ok = count_matches(&frame.before, registration.as_bytes()) == 1
            && frame.after.is_empty()
            && frame.placeholders == cells;
        if !virtual_ok {
            failures.push(if name == "kitty" {
                "kitty frame 1: a virtual placement and placeholder cells"
            } else {
                "tmux frame 1: a virtual placement and placeholder cells"
            });
        }
        let silent = render_frame_bytes(&mut renderer, rect);
        if !silent.is_empty() {
            failures.push(if name == "kitty" {
                "kitty unchanged frame: no bytes"
            } else {
                "tmux unchanged frame: no bytes"
            });
        }
        println!(
            "{name} frame 1: before cells {} bytes ending \"{}\", after cells {} bytes, placeholder cells {}",
            frame.before.len(),
            escaped(&frame.before[frame.before.len().saturating_sub(registration.len())..]),
            frame.after.len(),
            frame.placeholders
        );
    }

    if failures.is_empty() {
        println!("PLACEMENT_CHECKS_OK");
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "placement checks failed: {}",
            failures.join("; ")
        )))
    }
}

/// Count cells inside `rect` whose rendered text holds the Kitty placeholder
/// codepoint (U+10EEEE) — the same check a real terminal makes of the escape
/// sequence, done here against the headless buffer instead. A placeholder
/// cluster is multi-codepoint (base character plus combining diacritics), so
/// it is a pooled [`CellContent::Grapheme`]; resolving a pooled id back to
/// text is `AnsiWriter`'s job; a fresh [`GraphemePool`] still resolves it,
/// the same way `tests/retained_surface.rs`'s `cell_text` helper does,
/// because `draw_text` interns into the crate's global default pool.
fn count_placeholders(buffer: &OptimizedBuffer, rect: Rect) -> usize {
    let pool = GraphemePool::new();
    let mut count = 0usize;
    for y in rect.y..rect.y.saturating_add(rect.h) {
        for x in rect.x..rect.x.saturating_add(rect.w) {
            let Some(cell) = buffer.get(x, y) else {
                continue;
            };
            let mut writer = AnsiWriter::new(Vec::new());
            writer.write_cell_with_pool_and_link(cell, &pool, None);
            let text = String::from_utf8_lossy(writer.buffer());
            if text.contains(kitty_virtual::PLACEHOLDER) {
                count += 1;
            }
        }
    }
    count
}

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// Errors building the demo's generated PNG.
#[derive(Debug)]
enum PngError {
    /// The requested dimensions overflow a byte-length computation.
    TooLarge,
}

impl fmt::Display for PngError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => write!(f, "requested PNG dimensions overflow a byte length"),
        }
    }
}

impl std::error::Error for PngError {}

/// Build a `width` x `height` RGBA8 PNG: a diagonal color gradient interior
/// inside an 8px checkerboard border. No image crate: `IHDR`, one stored
/// (uncompressed) `IDAT` deflate stream, and `IEND`, written by hand.
fn build_png(width: u32, height: u32) -> Result<Vec<u8>, PngError> {
    let row_bytes = (width as usize).checked_mul(4).ok_or(PngError::TooLarge)?;
    let stride = row_bytes.checked_add(1).ok_or(PngError::TooLarge)?;
    let raw_len = stride
        .checked_mul(height as usize)
        .ok_or(PngError::TooLarge)?;

    let mut raw = Vec::with_capacity(raw_len);
    let border = 8u32;
    for y in 0..height {
        raw.push(0); // filter type: None
        for x in 0..width {
            let in_border = x < border || y < border || x + border >= width || y + border >= height;
            let [r, g, b] = if in_border {
                if (x / 4 + y / 4) % 2 == 0 {
                    [230, 230, 230]
                } else {
                    [40, 40, 40]
                }
            } else {
                let fx = f64::from(x) / f64::from(width.max(2) - 1);
                let fy = f64::from(y) / f64::from(height.max(2) - 1);
                [(fx * 255.0) as u8, (fy * 255.0) as u8, 128]
            };
            raw.extend_from_slice(&[r, g, b, 255]);
        }
    }

    let mut png = Vec::with_capacity(raw.len() + 64);
    png.extend_from_slice(&PNG_SIGNATURE);
    write_chunk(&mut png, *b"IHDR", &ihdr_data(width, height));
    write_chunk(&mut png, *b"IDAT", &zlib_stored(&raw));
    write_chunk(&mut png, *b"IEND", &[]);
    Ok(png)
}

fn ihdr_data(width: u32, height: u32) -> Vec<u8> {
    let mut data = Vec::with_capacity(13);
    data.extend_from_slice(&width.to_be_bytes());
    data.extend_from_slice(&height.to_be_bytes());
    // Bit depth 8, color type 6 (RGBA), compression 0, filter 0, interlace 0.
    data.extend_from_slice(&[8, 6, 0, 0, 0]);
    data
}

/// Wrap `raw` in a zlib stream: a 2-byte header, one or more stored
/// (uncompressed) deflate blocks, and an Adler-32 trailer.
fn zlib_stored(raw: &[u8]) -> Vec<u8> {
    const MAX_BLOCK: usize = 65_535;
    let mut out = Vec::with_capacity(raw.len() + 8);
    out.extend_from_slice(&[0x78, 0x01]); // deflate, no preset dictionary, fastest

    let mut offset = 0usize;
    loop {
        let end = (offset + MAX_BLOCK).min(raw.len());
        let chunk = &raw[offset..end];
        let is_final = end == raw.len();
        out.push(u8::from(is_final));
        let len = chunk.len() as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(chunk);
        offset = end;
        if is_final {
            break;
        }
    }

    out.extend_from_slice(&adler32(raw).to_be_bytes());
    out
}

fn write_chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(&kind);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(&kind);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

/// CRC-32 (ISO 3309 / ITU-T V.42), the checksum PNG chunks use.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = 0u32.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Adler-32, the zlib stream trailer checksum.
fn adler32(data: &[u8]) -> u32 {
    const MOD_ADLER: u32 = 65_521;
    let mut a = 1u32;
    let mut b = 0u32;
    for &byte in data {
        a = (a + u32::from(byte)) % MOD_ADLER;
        b = (b + a) % MOD_ADLER;
    }
    (b << 16) | a
}

fn parse_args(args: impl Iterator<Item = String>) -> io::Result<Config> {
    let mut config = Config::default();
    let mut args = args.peekable();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP_TEXT}");
                std::process::exit(0);
            }
            "--headless" => config.headless = true,
            "--headless-dump-json" => config.headless_dump_json = true,
            "--max-frames" => {
                let value = args.next().ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "missing value for --max-frames",
                    )
                })?;
                config.max_frames = Some(value.parse().map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidInput, "invalid --max-frames value")
                })?);
            }
            "--headless-size" => {
                let value = args.next().ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "missing value for --headless-size",
                    )
                })?;
                config.headless_size = parse_size(&value)?;
            }
            other => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unknown argument: {other}"),
                ));
            }
        }
    }

    Ok(config)
}

fn parse_size(value: &str) -> io::Result<(u16, u16)> {
    let (w, h) = value.split_once('x').ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "expected size in WxH format")
    })?;
    let width = w
        .parse::<u16>()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid width"))?;
    let height = h
        .parse::<u16>()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid height"))?;
    Ok((width.max(1), height.max(1)))
}
