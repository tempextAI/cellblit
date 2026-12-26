//! Behaviour tests for the six stateful post effects of upstream
//! `post/effects.ts`.
//!
//! Each test replays one upstream reference scenario, prints the cells in the
//! format of its `dump()`, and compares the lines with
//! `tests/fixtures/post_effects_upstream.out`. E9 checks a documented
//! difference from upstream and has no upstream line.
//!
//! The random effects take the seeded `mulberry32` source of the upstream run
//! as a closure, so the Rust effects see the same numbers in the same order.

use cellblit::post::{
    CloudsEffect, CrtRollingBarEffect, DistortionEffect, FlamesEffect, RainbowTextEffect,
    VignetteEffect,
};
use cellblit::{Cell, CellContent, OptimizedBuffer, RgbTriplet, Rgba, Style};

/// Lines 3 to 186 of the upstream output, `oracle82.out`.
const UPSTREAM: &str = include_str!("fixtures/post_effects_upstream.out");

/// Dump part: the character code of each cell (`ch=`).
const CH: u8 = 1;
/// Dump part: the foreground of each cell (`fg=`).
const FG: u8 = 2;
/// Dump part: the background of each cell (`bg=`).
const BG: u8 = 4;
/// Dump option: print column 0 only (upstream `col0`).
const COL0: u8 = 8;

const WHITE: Rgba = rgb(255, 255, 255);
const BLACK: Rgba = rgb(0, 0, 0);

/// The seeded random source of the upstream run: `mulberry32` in
/// `oracle82.ts`, in `u32` wrapping arithmetic, with a count of its calls.
struct Mulberry32 {
    state: u32,
    /// The number of values drawn so far.
    pub calls: u32,
}

impl Mulberry32 {
    const fn new(seed: u32) -> Self {
        Self {
            state: seed,
            calls: 0,
        }
    }

    /// The next value in `0.0..1.0`.
    fn next_value(&mut self) -> f64 {
        self.calls += 1;
        self.state = self.state.wrapping_add(0x6d2b_79f5);
        let mut t = self.state;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 0x3d));
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
}

/// An opaque colour, as upstream `RGBA.fromInts(r, g, b, 255)`.
const fn rgb(r: u8, g: u8, b: u8) -> Rgba {
    Rgba::from_rgb_u8(r, g, b)
}

/// A cell with one character and two colours, no attributes and no link.
fn text_cell(ch: char, fg: Rgba, bg: Rgba) -> Cell {
    Cell::new(ch, Style::fg(fg).with_bg(bg))
}

/// The distortion grid of the upstream run, for rows `width` cells wide.
///
/// Each cell holds a distinct letter, foreground `x * 20, y * 80, 100` and
/// background `0, x * 20, y * 80`.
fn letter_cell(width: u32, x: u32, y: u32) -> Cell {
    let letter = char::from(b'A' + (y * width + x) as u8);
    let (red, green) = ((x * 20) as u8, (y * 80) as u8);
    text_cell(letter, rgb(red, green, 100), rgb(0, red, green))
}

/// A `width` x `height` buffer whose cell at `(x, y)` is `cell(x, y)`.
///
/// Each cell is stored unchanged, as upstream `setCell(x, y, char, fg, bg, 0)`
/// stores it: `set` blends only under an opacity below 1, and every colour
/// here is opaque.
fn fill(width: u32, height: u32, cell: impl Fn(u32, u32) -> Cell) -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(width, height);
    for y in 0..height {
        for x in 0..width {
            buffer.set(x, y, cell(x, y));
        }
    }
    buffer
}

/// The character code that a dump prints: the code point of a single
/// character, 0 for any other content.
fn code_point(content: CellContent) -> u32 {
    content.as_char().map_or(0, u32::from)
}

/// The 8-bit channels of each colour, as upstream `px()` prints them.
fn channels(row: &[Cell], colour: impl Fn(&Cell) -> Rgba) -> String {
    let parts: Vec<String> = row
        .iter()
        .map(|cell| {
            let (r, g, b) = colour(cell).to_rgb_u8();
            format!("{r},{g},{b}")
        })
        .collect();
    parts.join(" ")
}

/// The lines upstream `dump()` prints for `buffer`: one per row, with the
/// parts that `what` names, in the order `ch`, `fg`, `bg`.
fn dump(tag: &str, buffer: &OptimizedBuffer, what: u8) -> Vec<String> {
    let columns = if (what & COL0) != 0 {
        1
    } else {
        buffer.width()
    };
    let mut lines = Vec::new();
    for y in 0..buffer.height() {
        let row: Vec<Cell> = (0..columns)
            .filter_map(|x| buffer.get(x, y).copied())
            .collect();
        let mut parts = vec![format!("{tag} y{y}")];
        if (what & CH) != 0 {
            let codes: Vec<String> = row
                .iter()
                .map(|cell| format!("{:x}", code_point(cell.content)))
                .collect();
            parts.push(format!("ch={}", codes.join(" ")));
        }
        if (what & FG) != 0 {
            parts.push(format!("fg={}", channels(&row, |cell| cell.fg)));
        }
        if (what & BG) != 0 {
            parts.push(format!("bg={}", channels(&row, |cell| cell.bg)));
        }
        lines.push(parts.join(" | "));
    }
    lines
}

/// The fixture lines that start with any of `prefixes`, in fixture order.
fn upstream(prefixes: &[&str]) -> Vec<&'static str> {
    UPSTREAM
        .lines()
        .filter(|line| prefixes.iter().any(|prefix| line.starts_with(prefix)))
        .collect()
}

/// A fixture line cut to its tag and its `bg=` part.
fn bg_only(line: &str) -> Result<String, Box<dyn std::error::Error>> {
    let (tag, _) = line.split_once(" | ").ok_or("a line without parts")?;
    let bg = line
        .split(" | ")
        .find(|part| part.starts_with("bg="))
        .ok_or("a line without a bg= part")?;
    Ok(format!("{tag} | {bg}"))
}

/// The cell at `(x, y)`.
fn cell_at(buffer: &OptimizedBuffer, x: u32, y: u32) -> Result<Cell, Box<dyn std::error::Error>> {
    Ok(*buffer.get(x, y).ok_or("a cell outside the buffer")?)
}

/// The 8-bit foreground channels of the cell at `(x, y)`.
fn fg_at(
    buffer: &OptimizedBuffer,
    x: u32,
    y: u32,
) -> Result<RgbTriplet, Box<dyn std::error::Error>> {
    Ok(cell_at(buffer, x, y)?.fg.to_rgb_u8())
}

/// The 8-bit background channels of the cell at `(x, y)`.
fn bg_at(
    buffer: &OptimizedBuffer,
    x: u32,
    y: u32,
) -> Result<RgbTriplet, Box<dyn std::error::Error>> {
    Ok(cell_at(buffer, x, y)?.bg.to_rgb_u8())
}

/// The single character at `(x, y)`, if the cell holds one.
fn char_at(
    buffer: &OptimizedBuffer,
    x: u32,
    y: u32,
) -> Result<Option<char>, Box<dyn std::error::Error>> {
    Ok(cell_at(buffer, x, y)?.content.as_char())
}

/// The characters of row `y`.
fn row_text(buffer: &OptimizedBuffer, y: u32) -> String {
    (0..buffer.width())
        .filter_map(|x| buffer.get(x, y).and_then(|cell| cell.content.as_char()))
        .collect()
}

/// The S4 grid: white foregrounds, except 230 grey at `(1, 0)`, 229,255,255
/// at `(2, 0)` and red at `(3, 0)`, all on black.
fn rainbow_cell(x: u32, y: u32) -> Cell {
    let fg = match (x, y) {
        (1, 0) => rgb(230, 230, 230),
        (2, 0) => rgb(229, 255, 255),
        (3, 0) => rgb(255, 0, 0),
        _ => WHITE,
    };
    text_cell('x', fg, BLACK)
}

/// One distortion scenario of upstream `run()`.
///
/// Each frame applies `effect` to a fresh 12 x 3 letter grid, with the
/// source seeded once by `seed`, and prints the call count and every cell.
/// Returns each frame's buffer with its number of random calls.
fn run_distortion(
    tag: &str,
    seed: u32,
    effect: &mut DistortionEffect,
    frames: &[f64],
    lines: &mut Vec<String>,
) -> Vec<(OptimizedBuffer, u32)> {
    let mut source = Mulberry32::new(seed);
    let mut results = Vec::new();
    for (index, &dt) in frames.iter().enumerate() {
        let mut buffer = fill(12, 3, |x, y| letter_cell(12, x, y));
        let before = source.calls;
        effect.apply(&mut buffer, dt, || source.next_value());
        let calls = source.calls - before;
        lines.push(format!("{tag} frame{index} dt{dt} calls={calls}"));
        lines.extend(dump(&format!("{tag} frame{index}"), &buffer, CH | FG | BG));
        results.push((buffer, calls));
    }
    results
}

/// E1: upstream `.out:3-23`.
#[test]
fn a_vignette_darkens_by_distance_from_the_centre() -> Result<(), Box<dyn std::error::Error>> {
    let uniform = |_: u32, _: u32| text_cell('x', WHITE, rgb(200, 100, 50));
    let mut lines = Vec::new();
    let mut vignette = VignetteEffect::default();
    let mut default_frame = fill(6, 4, uniform);
    vignette.apply(&mut default_frame);
    lines.extend(dump("S1 default", &default_frame, FG | BG));
    vignette.set_strength(0.8);
    lines.push(format!("S1 strength={}", vignette.strength()));
    let mut buffer = fill(6, 4, uniform);
    vignette.apply(&mut buffer);
    lines.extend(dump("S1 s0.8", &buffer, BG));
    buffer = fill(3, 2, uniform);
    vignette.apply(&mut buffer);
    lines.extend(dump("S1 s0.8 3x2", &buffer, BG));
    vignette.set_strength(-1.0);
    lines.push(format!("S1 strength={}", vignette.strength()));
    let mut zero_frame = fill(6, 4, uniform);
    vignette.apply(&mut zero_frame);
    lines.extend(dump("S1 s-1", &zero_frame, BG));
    let mut doubled = VignetteEffect::new(2.0);
    lines.push(format!("S1 ctor2 strength={}", doubled.strength()));
    let mut doubled_frame = fill(6, 4, uniform);
    doubled.apply(&mut doubled_frame);
    lines.extend(dump("S1 ctor2", &doubled_frame, BG));

    assert_eq!(lines, upstream(&["S1 "]));
    assert_eq!(bg_at(&default_frame, 3, 2)?, (200, 100, 50), "centre");
    assert_eq!(fg_at(&default_frame, 3, 2)?, (255, 255, 255), "centre");
    assert_eq!(
        dump("S1 s-1", &zero_frame, CH | FG | BG),
        dump("S1 s-1", &fill(6, 4, uniform), CH | FG | BG),
        "strength 0 leaves every cell"
    );
    assert_eq!(bg_at(&doubled_frame, 0, 0)?, (0, 0, 0), "corner at 2");
    Ok(())
}

/// E2: upstream `.out:26-29`; lines 24 and 25 hold upstream pool ids.
#[test]
fn a_vignette_gives_a_grapheme_run_one_attenuation() -> Result<(), Box<dyn std::error::Error>> {
    let grey = rgb(200, 200, 200);
    let blank = |_: u32, _: u32| text_cell(' ', WHITE, grey);
    let style = Style::fg(WHITE).with_bg(grey);
    let mut text = fill(8, 2, blank);
    text.draw_text(0, 0, "a\u{6f22}b\u{1f44d}\u{1f3fd}c", style);
    text.draw_text(0, 1, "\u{6f22}\u{5b57}e\u{301}x", style);
    VignetteEffect::new(0.9).apply(&mut text);
    let mut plain = fill(8, 2, blank);
    VignetteEffect::new(0.9).apply(&mut plain);
    let mut lines = dump("S2 after", &text, BG);
    lines.extend(dump("S2 plain", &plain, BG));
    let wanted = upstream(&["S2 after ", "S2 plain "])
        .into_iter()
        .map(bg_only)
        .collect::<Result<Vec<String>, _>>()?;

    assert_eq!(lines, wanted);
    assert_eq!(bg_at(&text, 1, 0)?, (147, 147, 147), "漢, first cell");
    assert_eq!(bg_at(&text, 2, 0)?, (147, 147, 147), "漢, second cell");
    assert_eq!(bg_at(&plain, 1, 0)?, (94, 94, 94), "the same cell, plain");
    for x in 0..5 {
        assert_eq!(bg_at(&text, x, 1)?, (158, 158, 158), "row 1 column {x}");
    }
    Ok(())
}

/// E3: upstream `.out:30-91`.
#[test]
fn a_rolling_bar_moves_by_speed_per_second_of_milliseconds()
-> Result<(), Box<dyn std::error::Error>> {
    let uniform = |_: u32, _: u32| text_cell('x', rgb(100, 150, 200), rgb(40, 80, 120));
    let mut lines = Vec::new();
    let mut bar = CrtRollingBarEffect::default();
    let mut frames = Vec::new();
    for dt in [1_000.0, 9_000.0, 4_000.0, 14_000.0] {
        let mut buffer = fill(3, 10, uniform);
        bar.apply(&mut buffer, dt);
        lines.extend(dump(&format!("S3 dt{dt}"), &buffer, FG | BG | COL0));
        frames.push(buffer);
    }
    let mut clamped = CrtRollingBarEffect::new(0.5, 0.9, 5.0, 2.0);
    lines.push(format!(
        "S3 clamp height={} intensity={} fade={}",
        clamped.height(),
        clamped.intensity(),
        clamped.fade_distance()
    ));
    let mut buffer = fill(3, 10, uniform);
    clamped.apply(&mut buffer, 5_000.0);
    lines.extend(dump("S3 clamped dt5000", &buffer, FG | BG | COL0));
    let mut backwards = CrtRollingBarEffect::new(-1.0, 0.15, 0.3, 0.3);
    buffer = fill(3, 10, uniform);
    backwards.apply(&mut buffer, 1_000.0);
    lines.extend(dump("S3 speed-1 dt1000", &buffer, FG | COL0));
    backwards.set_speed(-3.0);
    lines.push(format!("S3 speed={}", backwards.speed()));
    let first = frames.first().ok_or("no first frame")?;
    let wrapped = frames.last().ok_or("no last frame")?;

    assert_eq!(lines, upstream(&["S3 "]));
    assert_eq!(fg_at(first, 0, 0)?, (130, 195, 255), "row 0 after 1000 ms");
    assert_eq!(fg_at(first, 0, 1)?, (110, 164, 219), "row 1 after 1000 ms");
    assert_eq!(fg_at(first, 0, 2)?, (100, 150, 200), "row 2 after 1000 ms");
    assert_eq!(fg_at(wrapped, 0, 0)?, (123, 184, 245), "row 0, wrapped");
    assert_eq!(fg_at(wrapped, 0, 1)?, (125, 187, 250), "row 1, wrapped");
    Ok(())
}

/// E4: upstream `.out:92-101`.
#[test]
fn rainbow_text_recolours_only_white_foregrounds() -> Result<(), Box<dyn std::error::Error>> {
    let mut lines = Vec::new();
    let mut rainbow = RainbowTextEffect::default();
    let mut start = fill(6, 3, rainbow_cell);
    rainbow.apply(&mut start, 0.0);
    lines.extend(dump("S4 t0", &start, FG | BG));
    let mut later = fill(6, 3, rainbow_cell);
    rainbow.apply(&mut later, 100.0);
    lines.extend(dump("S4 dt100", &later, FG));
    let mut clamped = RainbowTextEffect::default();
    clamped.set_repeats(0.0);
    clamped.set_saturation(2.0);
    clamped.set_value(0.5);
    clamped.set_speed(-1.0);
    lines.push(format!(
        "S4 clamp repeats={} saturation={} value={} speed={}",
        clamped.repeats(),
        clamped.saturation(),
        clamped.value(),
        clamped.speed()
    ));
    let mut buffer = fill(6, 3, rainbow_cell);
    clamped.apply(&mut buffer, 5.0);
    lines.extend(dump("S4 clamped", &buffer, FG));

    assert_eq!(lines, upstream(&["S4 "]));
    assert_eq!(fg_at(&later, 2, 0)?, (229, 255, 255), "229 fails the test");
    assert_eq!(fg_at(&later, 3, 0)?, (255, 0, 0), "red keeps its colour");
    assert_ne!(fg_at(&start, 1, 0)?, (230, 230, 230), "230 passes the test");
    assert_ne!(fg_at(&later, 1, 0)?, fg_at(&start, 1, 0)?, "the hue moves");
    Ok(())
}

/// E5: upstream `.out:102-120`.
#[test]
fn flames_follow_the_seeded_noise_frame_by_frame() -> Result<(), Box<dyn std::error::Error>> {
    let ember = |_: u32, _: u32| text_cell('x', WHITE, rgb(10, 20, 30));
    let mut lines = Vec::new();
    let mut default_source = Mulberry32::new(7);
    let mut flames = FlamesEffect::new(0.03, 0.02, 0.8, || default_source.next_value());
    lines.push(format!("S5 ctor calls={}", default_source.calls));
    let mut first = fill(6, 4, ember);
    flames.apply(&mut first, 1.0);
    lines.extend(dump("S5 default dt1", &first, BG));
    let mut hot = fill(6, 4, ember);
    flames.apply(&mut hot, 100.0);
    lines.extend(dump("S5 default dt100", &hot, BG));
    let mut custom_source = Mulberry32::new(8);
    let mut custom = FlamesEffect::new(0.4, 0.5, 1.0, || custom_source.next_value());
    lines.push(format!("S5 ctor2 calls={}", custom_source.calls));
    let mut custom_frame = fill(6, 4, ember);
    custom.apply(&mut custom_frame, 1.0);
    lines.extend(dump("S5 custom dt1", &custom_frame, FG | BG));
    let mut buffer = fill(6, 4, ember);
    custom.apply(&mut buffer, 1.0);
    lines.extend(dump("S5 custom dt1 again", &buffer, BG));
    custom.set_intensity(3.0);
    custom.set_scale(0.0);
    custom.set_speed(-2.0);
    lines.push(format!(
        "S5 clamp intensity={} scale={} speed={} calls={}",
        custom.intensity(),
        custom.scale(),
        custom.speed(),
        custom_source.calls
    ));

    assert_eq!(lines, upstream(&["S5 "]));
    assert_eq!(default_source.calls, 255, "the default effect's table");
    assert_eq!(custom_source.calls, 255, "the custom effect's table");
    assert_eq!(bg_at(&first, 0, 0)?, (67, 20, 30), "green keeps its 20");
    assert_eq!(bg_at(&hot, 4, 0)?, (104, 54, 30), "per-channel max");
    for y in 0..4 {
        for x in 0..6 {
            assert_eq!(
                fg_at(&custom_frame, x, y)?,
                (255, 255, 255),
                "fg at ({x}, {y})"
            );
        }
    }
    Ok(())
}

/// E6: upstream `.out:121-134`.
#[test]
fn clouds_darken_only_the_background() -> Result<(), Box<dyn std::error::Error>> {
    let sky = |_: u32, _: u32| text_cell('x', WHITE, rgb(200, 150, 100));
    let mut lines = Vec::new();
    let mut custom_source = Mulberry32::new(11);
    let mut clouds = CloudsEffect::new(0.3, 0.5, 0.9, 0.8, || custom_source.next_value());
    lines.push(format!("S6 ctor calls={}", custom_source.calls));
    let mut first = fill(6, 4, sky);
    clouds.apply(&mut first, 1.0);
    lines.extend(dump("S6 custom dt1", &first, FG | BG));
    let mut second = fill(6, 4, sky);
    clouds.apply(&mut second, 2.0);
    lines.extend(dump("S6 custom dt2", &second, BG));
    let mut default_source = Mulberry32::new(12);
    let mut defaults = CloudsEffect::new(0.02, 0.5, 0.6, 0.7, || default_source.next_value());
    let mut buffer = fill(6, 4, sky);
    defaults.apply(&mut buffer, 1.0);
    lines.extend(dump("S6 default dt1", &buffer, BG));
    defaults.set_scale(0.0);
    defaults.set_speed(-1.0);
    defaults.set_density(2.0);
    defaults.set_darkness(-1.0);
    lines.push(format!(
        "S6 clamp scale={} speed={} density={} darkness={}",
        defaults.scale(),
        defaults.speed(),
        defaults.density(),
        defaults.darkness()
    ));

    assert_eq!(lines, upstream(&["S6 "]));
    assert_eq!(bg_at(&first, 0, 0)?, (171, 128, 86), "the first frame");
    assert_eq!(bg_at(&second, 0, 0)?, (159, 119, 80), "the second frame");
    assert_ne!(bg_at(&first, 0, 0)?, bg_at(&second, 0, 0)?, "time moves");
    for y in 0..4 {
        for x in 0..6 {
            assert_eq!(fg_at(&first, x, y)?, (255, 255, 255), "fg at ({x}, {y})");
        }
    }
    Ok(())
}

/// E7: upstream `.out:135-158`.
#[test]
fn distortion_glitches_follow_the_seeded_source() -> Result<(), Box<dyn std::error::Error>> {
    let mut lines = Vec::new();
    let mut effect = DistortionEffect::default();
    effect.glitch_chance_per_second = 50.0;
    let frames = run_distortion("S7a", 21, &mut effect, &[0.05; 6], &mut lines);
    let calls: Vec<u32> = frames.iter().map(|(_, calls)| *calls).collect();

    assert_eq!(lines, upstream(&["S7a "]));
    assert_eq!(calls, [6, 0, 0, 70, 35, 22]);
    assert_eq!(frames.len(), 6, "six frames");
    for (index, (buffer, _)) in frames.iter().take(3).enumerate() {
        assert_eq!(char_at(buffer, 0, 1)?, Some('R'), "frame {index}, row 1");
        assert_eq!(char_at(buffer, 7, 1)?, Some('M'), "frame {index}, row 1");
        assert_eq!(char_at(buffer, 0, 0)?, Some('A'), "frame {index}, row 0");
    }
    Ok(())
}

/// E8: upstream `.out:159-186`.
#[test]
fn distortion_shift_flip_and_colour_glitches_match_upstream()
-> Result<(), Box<dyn std::error::Error>> {
    let mut lines = Vec::new();
    let mut colour = DistortionEffect::default();
    colour.glitch_chance_per_second = 1_000.0;
    colour.color_glitch_chance = 1.0;
    colour.max_glitch_lines = 2.0;
    run_distortion("S7b", 22, &mut colour, &[0.05, 0.05], &mut lines);
    let mut shift = DistortionEffect::default();
    shift.glitch_chance_per_second = 1_000.0;
    shift.color_glitch_chance = 0.0;
    shift.shift_flip_ratio = 1.0;
    shift.max_shift_amount = 5.0;
    run_distortion("S7c", 23, &mut shift, &[0.05, 0.05], &mut lines);
    let mut flip = DistortionEffect::default();
    flip.glitch_chance_per_second = 1_000.0;
    flip.color_glitch_chance = 0.0;
    flip.shift_flip_ratio = 0.0;
    let flipped = run_distortion("S7d", 24, &mut flip, &[0.05], &mut lines);
    let mut idle = DistortionEffect::default();
    let still = run_distortion("S7e", 25, &mut idle, &[0.0, 0.0], &mut lines);
    let (flipped_frame, _) = flipped.first().ok_or("no S7d frame")?;
    let still_calls: Vec<u32> = still.iter().map(|(_, calls)| *calls).collect();
    let fresh = dump(
        "S7e",
        &fill(12, 3, |x, y| letter_cell(12, x, y)),
        CH | FG | BG,
    );

    assert_eq!(lines, upstream(&["S7b ", "S7c ", "S7d ", "S7e "]));
    assert_eq!(row_text(flipped_frame, 0), "LKJIHGFEDCBA", "the flip");
    assert_eq!(char_at(flipped_frame, 0, 1)?, Some('M'), "row 1 stays");
    assert_eq!(still_calls, [1, 1], "one call per idle frame");
    for (buffer, _) in &still {
        assert_eq!(dump("S7e", buffer, CH | FG | BG), fresh, "delta_time 0");
    }
    Ok(())
}

/// E9: a written difference, with no upstream line.
///
/// A shift wider than the row wraps inside it with `rem_euclid`, so each row
/// stays a reordering of its own cells.
#[test]
fn a_shift_wider_than_the_row_stays_inside_it() -> Result<(), Box<dyn std::error::Error>> {
    // Seed 28, picked by simulating upstream's burst draws (`effects.ts:60-98`)
    // in Python: 12 calls, row 2 shifts by -5, row 1 by 9, row 0 has no
    // glitch. Upstream's `srcX = (x - shift + width) % width` gives the same
    // columns as `rem_euclid` for shifts inside the row.
    let input = fill(4, 3, |x, y| letter_cell(4, x, y));
    let mut buffer = fill(4, 3, |x, y| letter_cell(4, x, y));
    let mut effect = DistortionEffect::default();
    effect.max_shift_amount = 10.0;
    effect.glitch_chance_per_second = 1_000.0;
    effect.color_glitch_chance = 0.0;
    effect.shift_flip_ratio = 1.0;
    let mut source = Mulberry32::new(28);
    effect.apply(&mut buffer, 0.05, || source.next_value());

    assert_eq!(source.calls, 12, "the simulated burst");
    for y in 0..3 {
        for x in 0..4 {
            let original = cell_at(&input, x, y)?;
            let copies = (0..4)
                .filter(|&column| buffer.get(column, y) == Some(&original))
                .count();
            assert_eq!(copies, 1, "row {y} holds its cell {x} once");
        }
    }
    for (y, shift) in [(1, 9_i64), (2, -5)] {
        for x in 0..4 {
            let from = u32::try_from((i64::from(x) - shift).rem_euclid(4))?;
            assert_eq!(
                cell_at(&buffer, x, y)?,
                cell_at(&input, from, y)?,
                "({x}, {y})"
            );
        }
    }
    assert_eq!(row_text(&buffer, 0), "ABCD", "row 0 has no glitch");
    assert_eq!(row_text(&buffer, 1), "HEFG", "row 1 by 9, that is 1");
    assert_eq!(row_text(&buffer, 2), "JKLI", "row 2 by -5, that is 3");
    Ok(())
}

#[test]
fn chromatic_aberration_replaces_only_foreground_intent() -> Result<(), Box<dyn std::error::Error>>
{
    use cellblit::cell::{Ansi16Color, CellColorIntent};
    use cellblit::post::apply_chromatic_aberration;

    let mut buffer = fill(3, 1, |x, _| {
        let mut cell = text_cell('a', rgb(10 + x as u8 * 30, 20, 30 + x as u8 * 30), BLACK);
        cell.fg_intent = CellColorIntent::Named(Ansi16Color::Red);
        cell.bg_intent = CellColorIntent::Default;
        cell
    });
    apply_chromatic_aberration(&mut buffer, 1.0);
    let cell = cell_at(&buffer, 0, 0)?;
    assert_eq!(
        (cell.fg.to_rgb_u8(), cell.fg_intent),
        ((10, 20, 60), CellColorIntent::Rgba)
    );
    assert_eq!((cell.bg, cell.bg_intent), (BLACK, CellColorIntent::Default));
    Ok(())
}

#[test]
fn bloom_replaces_both_intents_but_zero_strength_keeps_them()
-> Result<(), Box<dyn std::error::Error>> {
    use cellblit::cell::{Ansi16Color, CellColorIntent};
    use cellblit::post::BloomEffect;

    let mut buffer = fill(3, 1, |x, _| {
        let mut cell = text_cell('a', if x == 0 { WHITE } else { BLACK }, BLACK);
        cell.fg_intent = CellColorIntent::Named(Ansi16Color::White);
        cell.bg_intent = CellColorIntent::Default;
        cell
    });
    let before = buffer.cells().to_vec();
    BloomEffect::new(0.8, 0.0, 2.0).apply(&mut buffer);
    assert_eq!(buffer.cells(), before.as_slice());
    BloomEffect::new(0.8, 0.2, 2.0).apply(&mut buffer);
    let neighbor = cell_at(&buffer, 1, 0)?;
    assert_eq!(
        (neighbor.fg.to_rgb_u8(), neighbor.fg_intent),
        ((38, 38, 38), CellColorIntent::Rgba)
    );
    assert_eq!(
        (neighbor.bg.to_rgb_u8(), neighbor.bg_intent),
        ((38, 38, 38), CellColorIntent::Rgba)
    );
    assert_eq!(
        cell_at(&buffer, 0, 0)?,
        before[0],
        "the source does not bloom onto itself"
    );
    Ok(())
}

#[test]
fn rolling_bar_replaces_intent_only_on_covered_rows() -> Result<(), Box<dyn std::error::Error>> {
    use cellblit::cell::{Ansi16Color, CellColorIntent};

    let mut seed = text_cell('a', rgb(40, 80, 120), rgb(20, 40, 60));
    seed.fg_intent = CellColorIntent::Named(Ansi16Color::Blue);
    seed.bg_intent = CellColorIntent::Default;
    let mut buffer = fill(1, 2, |_, _| seed);
    CrtRollingBarEffect::new(0.0, 0.5, 0.5, 0.0).apply(&mut buffer, 0.0);
    let covered = cell_at(&buffer, 0, 0)?;
    assert_eq!(
        (covered.fg.to_rgb_u8(), covered.fg_intent),
        ((60, 120, 180), CellColorIntent::Rgba)
    );
    assert_eq!(
        (covered.bg.to_rgb_u8(), covered.bg_intent),
        ((30, 60, 90), CellColorIntent::Rgba)
    );
    assert_eq!(
        cell_at(&buffer, 0, 1)?,
        seed,
        "the row outside the bar keeps its colours and intent"
    );
    Ok(())
}

#[test]
fn rainbow_replaces_white_foreground_intent_only() -> Result<(), Box<dyn std::error::Error>> {
    use cellblit::cell::{Ansi16Color, CellColorIntent};

    let seed = |fg: Rgba| {
        let mut cell = text_cell('a', fg, BLACK);
        cell.fg_intent = CellColorIntent::Default;
        cell.bg_intent = CellColorIntent::Named(Ansi16Color::Black);
        cell
    };
    let below_threshold = rgb(229, 229, 229);
    let mut buffer = fill(2, 1, |x, _| {
        seed(if x == 0 { WHITE } else { below_threshold })
    });
    RainbowTextEffect::default().apply(&mut buffer, 0.0);
    let changed = cell_at(&buffer, 0, 0)?;
    assert_eq!(
        (changed.fg.to_rgb_u8(), changed.fg_intent),
        ((255, 0, 0), CellColorIntent::Rgba)
    );
    assert_eq!(
        (changed.bg, changed.bg_intent),
        (BLACK, CellColorIntent::Named(Ansi16Color::Black))
    );
    assert_eq!(
        cell_at(&buffer, 1, 0)?,
        seed(below_threshold),
        "a foreground below the white threshold keeps its colour and intent"
    );
    Ok(())
}

#[test]
fn distortion_recolour_replaces_both_intents_in_its_run() -> Result<(), Box<dyn std::error::Error>>
{
    use cellblit::cell::{Ansi16Color, CellColorIntent};

    let mut seed = text_cell('a', WHITE, WHITE);
    seed.fg_intent = CellColorIntent::Named(Ansi16Color::White);
    seed.bg_intent = CellColorIntent::Default;
    let mut buffer = fill(2, 1, |_, _| seed);
    let mut effect = DistortionEffect::default();
    effect.glitch_chance_per_second = 1_000.0;
    effect.color_glitch_chance = 1.0;
    effect.apply(&mut buffer, 0.01, || 0.0);
    let changed = cell_at(&buffer, 0, 0)?;
    assert_eq!(
        (changed.fg, changed.fg_intent),
        (BLACK, CellColorIntent::Rgba)
    );
    assert_eq!(
        (changed.bg, changed.bg_intent),
        (BLACK, CellColorIntent::Rgba)
    );
    assert_eq!(
        cell_at(&buffer, 1, 0)?,
        seed,
        "the cell after the glitch run keeps its colours and intent"
    );
    Ok(())
}

#[test]
fn distortion_moves_visible_text_with_distinct_intents_for_identical_rgba()
-> Result<(), Box<dyn std::error::Error>> {
    use cellblit::cell::{Ansi16Color, CellColorIntent};

    let mut buffer = fill(2, 1, |x, _| {
        let mut cell = text_cell(if x == 0 { 'A' } else { 'B' }, WHITE, BLACK);
        cell.fg_intent = if x == 0 {
            CellColorIntent::Named(Ansi16Color::White)
        } else {
            CellColorIntent::Default
        };
        cell.bg_intent = if x == 0 {
            CellColorIntent::Default
        } else {
            CellColorIntent::Named(Ansi16Color::Black)
        };
        cell
    });
    let left = cell_at(&buffer, 0, 0)?;
    let right = cell_at(&buffer, 1, 0)?;
    let mut effect = DistortionEffect::default();
    effect.glitch_chance_per_second = 1_000.0;
    effect.color_glitch_chance = 0.0;
    effect.shift_flip_ratio = 0.0;
    effect.apply(&mut buffer, 0.01, || 0.0);
    assert_eq!(cell_at(&buffer, 0, 0)?, right);
    assert_eq!(cell_at(&buffer, 1, 0)?, left);
    Ok(())
}

/// Flames compute a new background: a named or default background intent
/// must not survive under RGB the effect produced.
#[test]
fn flames_clear_background_intent_only_where_they_draw() -> Result<(), Box<dyn std::error::Error>> {
    use cellblit::cell::{Ansi16Color, CellColorIntent};
    let mut source = Mulberry32::new(7);
    let mut flames = FlamesEffect::new(0.03, 0.02, 0.8, || source.next_value());
    let mut buffer = fill(6, 4, |_, _| {
        let mut cell = text_cell('x', WHITE, rgb(10, 20, 30));
        cell.set_bg_named(Ansi16Color::Blue, rgb(10, 20, 30));
        cell
    });
    let before = buffer.clone();
    flames.apply(&mut buffer, 100.0);
    let mut changed = 0;
    for y in 0..4 {
        for x in 0..6 {
            let (old, new) = (
                before.get(x, y).ok_or("cell")?,
                buffer.get(x, y).ok_or("cell")?,
            );
            if old.bg == new.bg {
                assert_eq!(new.bg_intent, CellColorIntent::Named(Ansi16Color::Blue));
            } else {
                changed += 1;
                assert_eq!(new.bg_intent, CellColorIntent::Rgba, "({x}, {y})");
            }
        }
    }
    assert!(changed > 0, "the flames drew no cell");
    Ok(())
}
