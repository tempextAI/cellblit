//! Per-frame headless dump for `--headless-frames-json`.
//!
//! Prints one JSON document with the text, a column-preserving character grid
//! and a style hash of every row of every frame of a headless run. A later check (task e1k947, part 2) reads it
//! to find a page that changes for only one frame, including a change of
//! colour alone.

use super::{
    App, CellContent, Config, OptimizedBuffer, content, extract_buffer_row,
    frame_content_signature, headless_draw_frame,
};

/// One rendered frame.
pub struct FrameRecord {
    /// Frame index, from 0.
    pub index: u64,
    /// Text of each row, read back from the painted cells. Empty cells are
    /// dropped, as `--headless-dump-json` reads rows.
    pub rows: Vec<String>,
    /// One character per column of each row: an empty cell is a space, the
    /// second cell of a wide character is `\u{b7}`, and an extended grapheme
    /// is `\u{fffd}`. Columns line up across frames, so a check can compare
    /// single cells.
    pub grid: Vec<String>,
    /// Hash of the foreground, background and attributes of each row's cells.
    pub row_styles: Vec<String>,
    /// Whole-frame signature, the same value `--headless-dump-json` reports.
    pub content_hash: String,
}

/// Every frame of one headless run.
pub struct FrameDump {
    pub section: String,
    pub width: u16,
    pub height: u16,
    pub frames: Vec<FrameRecord>,
}

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn eat(hash: &mut u64, byte: u8) {
    *hash ^= u64::from(byte);
    *hash = hash.wrapping_mul(FNV_PRIME);
}

fn quantize(channel: f32) -> u8 {
    (channel.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// FNV-1a over the quantized colours and attribute bits of one row.
fn row_style_hash(buffer: &OptimizedBuffer, y: u32) -> String {
    let mut hash = FNV_OFFSET;
    for x in 0..buffer.width() {
        let Some(cell) = buffer.get(x, y) else {
            continue;
        };
        for channel in [
            cell.fg.r, cell.fg.g, cell.fg.b, cell.fg.a, cell.bg.r, cell.bg.g, cell.bg.b, cell.bg.a,
        ] {
            eat(&mut hash, quantize(channel));
        }
        for byte in cell.attributes.bits().to_le_bytes() {
            eat(&mut hash, byte);
        }
    }
    format!("{hash:016x}")
}

/// Row `y` of `buffer` with one character per column; see [`FrameRecord::grid`].
fn grid_row(buffer: &OptimizedBuffer, y: u32) -> String {
    (0..buffer.width())
        .map(|x| match buffer.get(x, y).map(|cell| &cell.content) {
            Some(CellContent::Char(c)) => *c,
            Some(CellContent::Grapheme(_)) => '\u{fffd}',
            Some(CellContent::Continuation) => '\u{b7}',
            Some(CellContent::Empty) | None => ' ',
        })
        .collect()
}

fn record_frame(index: u64, buffer: &OptimizedBuffer) -> FrameRecord {
    let width = buffer.width();
    let rows = (0..buffer.height())
        .map(|y| extract_buffer_row(buffer, y, 0, width))
        .collect();
    let grid = (0..buffer.height()).map(|y| grid_row(buffer, y)).collect();
    let row_styles = (0..buffer.height())
        .map(|y| row_style_hash(buffer, y))
        .collect();
    let (content_hash, _) = frame_content_signature(buffer);
    FrameRecord {
        index,
        rows,
        grid,
        row_styles,
        content_hash,
    }
}

/// Run the same frame loop as `run_headless` and record every frame.
pub fn collect_frames(config: &Config) -> FrameDump {
    let (width, height) = config.headless_size;
    let frame_count = config.max_frames.unwrap_or(10);

    let demo_content = content::DemoContent::default();
    let mut app = App::with_content(config, &demo_content);
    app.update_effective_caps(None);

    // Two buffers drawn in turn, as in `run_headless`.
    let mut current = OptimizedBuffer::new(u32::from(width), u32::from(height));
    let mut previous = OptimizedBuffer::new(u32::from(width), u32::from(height));
    let fixed_dt: f32 = 1.0 / 60.0;
    let mut frames = Vec::with_capacity(usize::try_from(frame_count).unwrap_or(64));

    for frame in 0..frame_count {
        app.frame_count = frame;
        app.clock.dt = fixed_dt;
        app.clock.t += fixed_dt;
        app.update_metrics();
        app.tick_tour();
        headless_draw_frame(&mut current, &app);
        frames.push(record_frame(frame, &current));
        std::mem::swap(&mut current, &mut previous);
    }

    FrameDump {
        section: app.section.name().to_string(),
        width,
        height,
        frames,
    }
}

/// A JSON string literal for `text`.
fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn json_string_list(items: &[String]) -> String {
    let parts: Vec<String> = items.iter().map(|item| json_string(item)).collect();
    format!("[{}]", parts.join(", "))
}

/// The dump as one JSON document.
pub fn frames_json(dump: &FrameDump) -> String {
    let frames: Vec<String> = dump
        .frames
        .iter()
        .map(|frame| {
            format!(
                "{{\"frame\": {}, \"content_hash\": {}, \"rows\": {}, \"grid\": {}, \"row_styles\": {}}}",
                frame.index,
                json_string(&frame.content_hash),
                json_string_list(&frame.rows),
                json_string_list(&frame.grid),
                json_string_list(&frame.row_styles)
            )
        })
        .collect();
    format!(
        "{{\n  \"section\": {},\n  \"width\": {},\n  \"height\": {},\n  \"frame_count\": {},\n  \"frames\": [\n    {}\n  ]\n}}",
        json_string(&dump.section),
        dump.width,
        dump.height,
        dump.frames.len(),
        frames.join(",\n    ")
    )
}

#[cfg(test)]
mod tests {
    use super::super::ParseResult;
    use super::*;
    use std::error::Error;
    use std::ffi::OsString;

    /// The Overview page as `--headless-dump-json` reported it at 80x24 after
    /// 10 frames, blessed by `tests/demo_showcase_pages.rs`.
    const OVERVIEW_SNAPSHOT: &str =
        include_str!("../../../tests/snapshots/demo_showcase_pages__page_overview.snap");

    fn parse(args: &[&str]) -> Result<Config, Box<dyn Error>> {
        let os_args: Vec<OsString> = args.iter().map(OsString::from).collect();
        match Config::from_args(os_args) {
            ParseResult::Config(config) => Ok(config),
            _ => Err(format!("{args:?} did not parse to a Config").into()),
        }
    }

    #[test]
    fn frames_json_parses_with_every_field() -> Result<(), Box<dyn Error>> {
        let config = parse(&[
            "demo_showcase",
            "--headless",
            "--headless-frames-json",
            "--max-frames",
            "3",
            "--headless-size",
            "40x12",
            "--section",
            "Overview",
        ])?;
        let json: serde_json::Value = serde_json::from_str(&frames_json(&collect_frames(&config)))?;
        assert_eq!(json["section"], "Overview");
        assert_eq!(json["frame_count"], 3);
        let frames = json["frames"].as_array().ok_or("no frames array")?;
        assert_eq!(frames.len(), 3);
        for frame in frames {
            for key in ["frame", "content_hash", "rows", "grid", "row_styles"] {
                assert!(!frame[key].is_null(), "a frame lacks {key}");
            }
        }
        Ok(())
    }

    #[test]
    fn five_frames_have_indices_and_one_entry_per_row() -> Result<(), Box<dyn Error>> {
        let config = parse(&[
            "demo_showcase",
            "--headless",
            "--headless-frames-json",
            "--max-frames",
            "5",
            "--headless-size",
            "40x10",
            "--section",
            "Overview",
        ])?;
        let dump = collect_frames(&config);

        let indices: Vec<u64> = dump.frames.iter().map(|frame| frame.index).collect();
        assert_eq!(indices, vec![0, 1, 2, 3, 4]);
        assert_eq!((dump.width, dump.height), (40, 10));
        assert_eq!(dump.section, "Overview");
        for frame in &dump.frames {
            assert_eq!(frame.rows.len(), 10, "frame {} rows", frame.index);
            assert_eq!(frame.row_styles.len(), 10, "frame {} styles", frame.index);
            assert!(
                frame.grid.len() == 10 && frame.grid.iter().all(|row| row.chars().count() == 40),
                "frame {} grid is not 10 rows of 40 columns",
                frame.index
            );
        }
        Ok(())
    }

    #[test]
    fn last_frame_matches_blessed_dump_json_signature() -> Result<(), Box<dyn Error>> {
        let body = OVERVIEW_SNAPSHOT
            .rsplit("---\n")
            .next()
            .ok_or("snapshot has no body")?;
        let blessed: serde_json::Value = serde_json::from_str(body)?;
        let blessed_hash = blessed["content_hash"]
            .as_str()
            .ok_or("snapshot has no content_hash")?;
        let blessed_top_bar = blessed["top_bar"]
            .as_str()
            .ok_or("snapshot has no top_bar")?;
        let blessed_frames = blessed["frames_rendered"]
            .as_u64()
            .ok_or("snapshot has no frames_rendered")?;

        let config = parse(&[
            "demo_showcase",
            "--headless",
            "--headless-frames-json",
            "--headless-size",
            "80x24",
            "--section",
            "Overview",
        ])?;
        let dump = collect_frames(&config);
        let last = dump.frames.last().ok_or("no frames recorded")?;

        assert_eq!(u64::try_from(dump.frames.len())?, blessed_frames);
        assert_eq!(last.content_hash, blessed_hash);
        assert_eq!(last.rows.first().map(String::as_str), Some(blessed_top_bar));
        Ok(())
    }
}
