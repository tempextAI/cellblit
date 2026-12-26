//! Stateful deterministic randomized model tests mirroring upstream
//! `anomalyco/opentui` C-ABI model checks (`#2234`, `#2241`, `#2245`):
//! - M1: 200-step randomized Kitty image placement and invalidation model
//!   verifying a shadow per-screen Kitty terminal stays in exact sync across
//!   `MainScreen`, `AlternateScreen`, `SplitFooter`, `ESC[2J/3J]`, split-footer
//!   replay resets, visibility toggles, add/remove, and forced repaints.
//! - M2: 100-frame randomized incremental `Renderer::present` vs fresh full
//!   repaint equivalence model verified through a headless `vt100` terminal
//!   across truecolor RGB, SGR styles, wide CJK glyphs, OSC 8 hyperlinks, and
//!   resizes.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::{Arc, Mutex};

use cellblit::buffer::OptimizedBuffer;
use cellblit::color::Rgba;
use cellblit::renderer::{Renderer, RendererOptions, ScreenMode};
use cellblit::retained::{
    CliRenderer, CliRendererConfig, PixelSource, Renderable, RenderableHandle, RenderableOptions,
    SurfaceOptions, SurfacePlacement, SurfaceRenderable, TextRenderable,
};
use cellblit::style::{Style, TextAttributes};
use cellblit::terminal::graphics::ImageId;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// A valid 1 x 1 red PNG (70 bytes).
const ONE_PIXEL_PNG: [u8; 70] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x56, 0xc7, 0x2f, 0x0d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// Deterministic xorshift64* PRNG (no external seed drift).
struct Rng(u64);

impl Rng {
    const fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn range(&mut self, bound: usize) -> usize {
        (self.next_u64() as usize) % bound
    }
}

#[derive(Clone, Default)]
struct SharedWriter(Arc<Mutex<Vec<u8>>>);

impl SharedWriter {
    fn take_bytes(&self) -> Vec<u8> {
        let mut guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::take(&mut *guard)
    }
}

impl io::Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Shadow Kitty terminal model tracking uploaded images and active placements
/// per screen (primary vs alternate), matching kitty and Ghostty behavior on
/// `ESC[?1049h/l]` and `ESC[2J/3J]`.
#[derive(Default)]
struct ShadowKittyTerminal {
    on_alt: bool,
    primary_uploaded: BTreeSet<u32>,
    primary_placed: BTreeSet<u32>,
    alt_uploaded: BTreeSet<u32>,
    alt_placed: BTreeSet<u32>,
    uploads_in_last_feed: usize,
}

impl ShadowKittyTerminal {
    fn active_sets(&mut self) -> (&mut BTreeSet<u32>, &mut BTreeSet<u32>) {
        if self.on_alt {
            (&mut self.alt_uploaded, &mut self.alt_placed)
        } else {
            (&mut self.primary_uploaded, &mut self.primary_placed)
        }
    }

    fn hidden_uploaded(&self) -> &BTreeSet<u32> {
        if self.on_alt {
            &self.primary_uploaded
        } else {
            &self.alt_uploaded
        }
    }

    fn active_placed(&self) -> &BTreeSet<u32> {
        if self.on_alt {
            &self.alt_placed
        } else {
            &self.primary_placed
        }
    }

    fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.uploads_in_last_feed = 0;
        let mut replies = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i..].starts_with(b"\x1b[6n") {
                replies.extend_from_slice(b"\x1b[1;1R");
                i += 4;
                continue;
            }
            if bytes[i..].starts_with(b"\x1b[?1049h") {
                self.on_alt = true;
                i += 8;
                continue;
            }
            if bytes[i..].starts_with(b"\x1b[?1049l") {
                self.on_alt = false;
                i += 8;
                continue;
            }
            if bytes[i..].starts_with(b"\x1b[2J") || bytes[i..].starts_with(b"\x1b[3J") {
                // kitty and Ghostty drop unplaced/cleared Kitty images on ESC[2J/3J].
                let (uploaded, placed) = self.active_sets();
                uploaded.clear();
                placed.clear();
                i += 4;
                continue;
            }
            if bytes[i..].starts_with(b"\x1b_G")
                && let Some(rel_end) = bytes[i + 3..].windows(2).position(|w| w == b"\x1b\\")
            {
                let body = String::from_utf8_lossy(&bytes[i + 3..i + 3 + rel_end]);
                let ctrl = body
                    .split_once(';')
                    .map_or_else(|| body.as_ref(), |(c, _)| c);
                self.apply_kitty_ctrl(ctrl);
                i += 3 + rel_end + 2;
                continue;
            }
            i += 1;
        }
        replies
    }

    fn apply_kitty_ctrl(&mut self, ctrl: &str) {
        let mut action = "";
        let mut delete_mode = "";
        let mut image_id: Option<u32> = None;
        let mut has_format = false;
        let mut is_virtual = false;
        for part in ctrl.split(',') {
            if let Some(v) = part.strip_prefix("a=") {
                action = v;
            } else if let Some(v) = part.strip_prefix("d=") {
                delete_mode = v;
            } else if let Some(v) = part.strip_prefix("i=") {
                image_id = v.parse::<u32>().ok();
            } else if part.starts_with("f=") {
                has_format = true;
            } else if part == "U=1" {
                is_virtual = true;
            }
        }
        let Some(id) = image_id else {
            return;
        };
        let (uploaded, placed) = self.active_sets();
        match action {
            "d" => {
                if delete_mode == "I" || delete_mode == "i" || delete_mode.is_empty() {
                    if !ctrl.split(',').any(|p| p.starts_with("p=")) {
                        uploaded.remove(&id);
                    }
                    placed.remove(&id);
                }
            }
            "p" => {
                if uploaded.contains(&id) {
                    placed.insert(id);
                }
            }
            "t" => {
                uploaded.insert(id);
                self.uploads_in_last_feed += 1;
            }
            "T" => {
                uploaded.insert(id);
                if !is_virtual {
                    placed.insert(id);
                }
                self.uploads_in_last_feed += 1;
            }
            "" if has_format => {
                uploaded.insert(id);
                self.uploads_in_last_feed += 1;
            }
            _ => {}
        }
    }
}

#[test]
fn m1_stateful_kitty_image_placement_and_invalidation_model() -> TestResult {
    let sink = SharedWriter::default();
    let mut cli = CliRenderer::with_terminal_config_and_writer(
        CliRendererConfig {
            width: 40,
            height: 12,
            screen_mode: ScreenMode::MainScreen,
            use_kitty_keyboard: None,
            use_mouse: false,
            testing: true,
            ..CliRendererConfig::default()
        },
        Box::new(sink.clone()),
    )?;
    cli.capabilities_mut().kitty_graphics = true;
    cli.capabilities_mut().kitty_unicode_placeholders = false;
    cli.capabilities_mut().tmux = false;
    let _ = sink.take_bytes();

    cli.root().add(Box::new(TextRenderable::new(
        "ticker",
        "0",
        RenderableOptions::default()
            .with_position(30, 0)
            .with_size(8, 1),
    )));

    let mut shadow = ShadowKittyTerminal::default();
    let mut rng = Rng::new(0x5EED_2026_1203);
    // Map slot (0..3) -> (image_id, handle, visible)
    let mut slots: BTreeMap<usize, (u32, RenderableHandle, bool)> = BTreeMap::new();
    let mut next_id = 300_u32;

    for step in 0..200_usize {
        let op = rng.range(9);
        let mut forced_only = false;
        match op {
            0..=1 => {
                // Add or replace a direct Kitty surface in slot 0..3.
                let slot = rng.range(3);
                if let Some((_, old_handle, _)) = slots.remove(&slot) {
                    assert!(cli.root().remove_handle(old_handle));
                }
                let id = next_id;
                next_id += 1;
                let surface = SurfaceRenderable::new(
                    SurfaceOptions::new(PixelSource::Png(ONE_PIXEL_PNG.to_vec()))
                        .with_image_id(ImageId::new(id)?)
                        .with_placement(SurfacePlacement::KittyDirect)
                        .with_renderable(
                            RenderableOptions::default()
                                .with_position((slot as i32) * 6, 0)
                                .with_size(4, 2),
                        ),
                );
                let handle = surface.handle();
                cli.root().add(Box::new(surface));
                slots.insert(slot, (id, handle, true));
            }
            2 => {
                // Remove an existing surface if present.
                let slot = rng.range(3);
                if let Some((_, handle, _)) = slots.remove(&slot) {
                    assert!(cli.root().remove_handle(handle));
                }
            }
            3 => {
                // Toggle visibility on an existing surface.
                let slot = rng.range(3);
                if let Some((_, handle, vis)) = slots.get_mut(&slot) {
                    *vis = !*vis;
                    if let Some(node) = cli
                        .root()
                        .get_by_handle_as_mut::<SurfaceRenderable>(*handle)
                    {
                        node.set_visible(*vis);
                    }
                }
            }
            4 => {
                // Switch between MainScreen, AlternateScreen, and SplitFooter.
                let target = match rng.range(3) {
                    0 => ScreenMode::MainScreen,
                    1 => ScreenMode::AlternateScreen,
                    _ => ScreenMode::SplitFooter { footer_height: 4 },
                };
                cli.set_screen_mode(target)?;
                let replies = shadow.feed(&sink.take_bytes());
                if !replies.is_empty() {
                    let _ = cli.filter_input(&replies);
                }
                // After any primary <-> alternate switch, the departing (now hidden)
                // screen must hold ZERO leftover Kitty images (#2253).
                if (target == ScreenMode::AlternateScreen) == shadow.on_alt {
                    assert!(
                        shadow.hidden_uploaded().is_empty(),
                        "step {step}: departing screen must have zero lingering Kitty images after switch to {target:?}, found {:?}",
                        shadow.hidden_uploaded()
                    );
                }
            }
            5 => {
                // Raw terminal screen clear ESC[2J] or ESC[3J] (#2251).
                let seq: &[u8] = if rng.range(2) == 0 {
                    b"\x1b[2J"
                } else {
                    b"\x1b[3J"
                };
                cli.write_terminal_output(seq)?;
                shadow.feed(&sink.take_bytes());
            }
            6 => {
                // Split-footer replay reset when in split-footer mode (#2251).
                if matches!(cli.screen_mode(), Some(ScreenMode::SplitFooter { .. })) {
                    cli.reset_split_footer_for_replay(rng.range(2) == 1)?;
                    shadow.feed(&sink.take_bytes());
                }
            }
            7 => {
                // Negative control: plain write + text repaint without screen clear
                // must NOT re-transmit already-placed Kitty images.
                cli.write_terminal_output(b"\x1b[0m")?;
                shadow.feed(&sink.take_bytes());
                if let Some(ticker) = cli.root().get_as_mut::<TextRenderable>("ticker") {
                    ticker.set_content(format!("{step}"));
                }
                forced_only = true;
            }
            _ => {
                // Explicit invalidate_kitty_images + shadow clear simulation.
                cli.invalidate_kitty_images();
                let (u, p) = shadow.active_sets();
                u.clear();
                p.clear();
            }
        }

        // Render frame and feed bytes into shadow Kitty terminal.
        let expected_before_already_placed: BTreeSet<u32> = slots
            .values()
            .filter(|(_, _, vis)| *vis)
            .map(|(id, _, _)| *id)
            .collect();
        let all_already_placed = expected_before_already_placed
            .iter()
            .all(|id| shadow.active_placed().contains(id));

        cli.render_frame()?;
        let replies = shadow.feed(&sink.take_bytes());
        if !replies.is_empty() {
            let _ = cli.filter_input(&replies);
        }
        // Honor follow-up render requests (e.g., split-footer direct placement
        // right after the footer rows are established on the first frame).
        if cli.take_render_request() {
            cli.render_frame()?;
            let follow_replies = shadow.feed(&sink.take_bytes());
            if !follow_replies.is_empty() {
                let _ = cli.filter_input(&follow_replies);
            }
        }

        if forced_only && all_already_placed {
            assert_eq!(
                shadow.uploads_in_last_feed, 0,
                "step {step}: forced text repaint without clear/switch must send 0 Kitty uploads"
            );
        }

        // Invariant: active screen's placed images equal the exact set of visible live surfaces.
        assert_eq!(
            shadow.active_placed(),
            &expected_before_already_placed,
            "step {step}: active screen placed Kitty images diverged from visible live tree (mode={:?})",
            cli.screen_mode()
        );
    }

    Ok(())
}

fn render_reference_screen(
    buf: &OptimizedBuffer,
    cols: u16,
    rows: u16,
) -> Result<vt100::Screen, Box<dyn std::error::Error>> {
    let sink = SharedWriter::default();
    let mut fresh = Renderer::new_with_writer(
        u32::from(cols),
        u32::from(rows),
        RendererOptions::default().with_query_capabilities(false),
        Box::new(sink.clone()),
    )?;
    let _ = sink.take_bytes();
    fresh
        .buffer()
        .draw_buffer_region(0, 0, buf, 0, 0, u32::from(cols), u32::from(rows), false);
    fresh.present()?;
    let bytes = sink.take_bytes();
    let mut parser = vt100::Parser::new(
        std::num::NonZeroU16::new(rows).ok_or("rows")?,
        std::num::NonZeroU16::new(cols).ok_or("cols")?,
        0,
    );
    parser.process(&bytes);
    Ok(parser.screen().clone())
}

fn screens_match(a: &vt100::Screen, b: &vt100::Screen, cols: u16, rows: u16) -> Result<(), String> {
    for row in 0..rows {
        for col in 0..cols {
            let ca = a.cell(row, col);
            let cb = b.cell(row, col);
            let (Some(ca), Some(cb)) = (ca, cb) else {
                continue;
            };
            // ECH and EL leave empty cells instead of printing spaces. With
            // no visible attributes, only the background distinguishes them.
            let plain_blank = |cell: &vt100::Cell| {
                matches!(cell.contents(), "" | " ")
                    && !cell.is_wide()
                    && !cell.is_wide_continuation()
                    && !cell.bold()
                    && !cell.italic()
                    && !cell.underline()
                    && !cell.inverse()
            };
            let both_plain_blank = plain_blank(ca) && plain_blank(cb);
            if (!both_plain_blank
                && (ca.contents() != cb.contents() || ca.fgcolor() != cb.fgcolor()))
                || ca.is_wide() != cb.is_wide()
                || ca.is_wide_continuation() != cb.is_wide_continuation()
                || ca.bgcolor() != cb.bgcolor()
                || ca.bold() != cb.bold()
                || ca.italic() != cb.italic()
                || ca.underline() != cb.underline()
                || ca.inverse() != cb.inverse()
            {
                return Err(format!(
                    "mismatch at ({col},{row}): inc=({:?}, fg={:?}, bg={:?}, b={}, i={}, u={}, inv={}) vs ref=({:?}, fg={:?}, bg={:?}, b={}, i={}, u={}, inv={})",
                    ca.contents(),
                    ca.fgcolor(),
                    ca.bgcolor(),
                    ca.bold(),
                    ca.italic(),
                    ca.underline(),
                    ca.inverse(),
                    cb.contents(),
                    cb.fgcolor(),
                    cb.bgcolor(),
                    cb.bold(),
                    cb.italic(),
                    cb.underline(),
                    cb.inverse(),
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn m2_stateful_vt100_incremental_present_equivalence_model() -> TestResult {
    let mut cols: u16 = 32;
    let mut rows: u16 = 10;
    let sink = SharedWriter::default();
    let mut renderer = Renderer::new_with_writer(
        u32::from(cols),
        u32::from(rows),
        RendererOptions::default().with_query_capabilities(false),
        Box::new(sink.clone()),
    )?;
    let _ = sink.take_bytes();

    let mut vt = vt100::Parser::new(
        std::num::NonZeroU16::new(rows).ok_or("rows")?,
        std::num::NonZeroU16::new(cols).ok_or("cols")?,
        0,
    );

    let mut rng = Rng::new(0xC0DE_2026_1203);
    let palette = [
        Rgba::from_rgb_u8(20, 24, 32),
        Rgba::from_rgb_u8(220, 60, 60),
        Rgba::from_rgb_u8(60, 200, 120),
        Rgba::from_rgb_u8(80, 140, 240),
        Rgba::from_rgb_u8(245, 220, 90),
    ];
    let snippets = ["hello", "RUST", "日本語", "A=B", "12345", "link!"];

    for frame in 0..100_usize {
        if frame > 0 && frame % 25 == 0 {
            cols = if cols == 32 { 24 } else { 32 };
            rows = if rows == 10 { 8 } else { 10 };
            renderer.resize(u32::from(cols), u32::from(rows))?;
            vt.screen_mut().set_size(
                std::num::NonZeroU16::new(rows).ok_or("rows")?,
                std::num::NonZeroU16::new(cols).ok_or("cols")?,
            );
            vt.process(&sink.take_bytes());
        }

        let bg = palette[rng.range(palette.len())];
        renderer.buffer().clear(bg);

        let ops = 3 + rng.range(6);
        for _ in 0..ops {
            let x = rng.range(usize::from(cols)) as u32;
            let y = rng.range(usize::from(rows)) as u32;
            let fg = palette[rng.range(palette.len())];
            let cell_bg = palette[rng.range(palette.len())];
            let mut attrs = TextAttributes::empty();
            if rng.range(2) == 1 {
                attrs |= TextAttributes::BOLD;
            }
            if rng.range(3) == 0 {
                attrs |= TextAttributes::ITALIC;
            }
            if rng.range(3) == 0 {
                attrs |= TextAttributes::UNDERLINE;
            }
            if rng.range(4) == 0 {
                attrs |= TextAttributes::INVERSE;
            }
            let mut style = Style {
                fg: Some(fg),
                bg: Some(cell_bg),
                attributes: attrs,
            };
            let text = snippets[rng.range(snippets.len())];
            if rng.range(4) == 0 {
                let link_id = renderer.link_pool().alloc("https://example.invalid/doc");
                style = style.with_link(link_id);
            }
            renderer.buffer().draw_text(x, y, text, style);
        }

        // Snapshot back buffer before present so we can compare against a fresh full repaint.
        let mut expected_buf = OptimizedBuffer::new(u32::from(cols), u32::from(rows));
        expected_buf.draw_buffer_region(
            0,
            0,
            renderer.buffer(),
            0,
            0,
            u32::from(cols),
            u32::from(rows),
            false,
        );

        renderer.present()?;
        let delta_bytes = sink.take_bytes();
        vt.process(&delta_bytes);

        let ref_screen = render_reference_screen(&expected_buf, cols, rows)?;
        screens_match(vt.screen(), &ref_screen, cols, rows)
            .map_err(|msg| format!("frame {frame}: {msg}"))?;
    }

    // Negative control: mutating 1 cell in reference buffer MUST be caught by screens_match.
    let mut mutated = OptimizedBuffer::new(u32::from(cols), u32::from(rows));
    mutated.draw_buffer_region(
        0,
        0,
        renderer.front_buffer(),
        0,
        0,
        u32::from(cols),
        u32::from(rows),
        false,
    );
    mutated.draw_text(
        0,
        0,
        "Z",
        Style::fg(Rgba::from_rgb_u8(1, 2, 3)).with_bg(Rgba::from_rgb_u8(4, 5, 6)),
    );
    let mutated_screen = render_reference_screen(&mutated, cols, rows)?;
    assert!(
        screens_match(vt.screen(), &mutated_screen, cols, rows).is_err(),
        "negative control: comparator must detect a 1-cell divergence"
    );

    Ok(())
}
