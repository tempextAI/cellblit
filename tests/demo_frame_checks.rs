//! Frame-by-frame checks of every page of the official demo (e1k947).
//!
//! `tests/demo_showcase_pages.rs` checks what each page draws once it has
//! settled. This file checks what each page draws over time, from the
//! per-frame dump `demo_showcase --headless-frames-json` prints. The page list
//! comes from `--list-sections`, so a new page is covered the moment it exists.
//!
//! Two checks per page:
//!
//! 1. Nothing flashes for one frame. A cell whose character differs from the
//!    frames on both sides while those two frames agree is a one-frame pop, and
//!    so is a row whose style fingerprint does the same, so a flash of colour
//!    alone counts. Cells are compared one by one because many rows hold an
//!    animation that changes the row on every frame. Counters and animations
//!    change on every frame or hold for several, so they never match this
//!    pattern. A colour flash inside a row whose style animates on every frame
//!    is not seen.
//! 2. A frame strip is written for each page under `CARGO_TARGET_TMPDIR`, so a
//!    reader can see sampled frames of every page side by side.
//!
//! The first three frames are skipped: a page buffer takes three frames to
//! settle. The idea of a contact sheet and a pop check comes from fframes
//! (MIT); no code was taken from it.

use std::collections::HashMap;
use std::error::Error;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

type TestResult = Result<(), Box<dyn Error>>;

/// Buffer size every page is rendered at, as in `demo_showcase_pages.rs`.
const PAGE_SIZE: &str = "80x24";
/// Frames rendered per page.
const FRAMES: usize = 24;
/// Frames a page buffer takes to settle; no check reads them.
const SETTLE: usize = 3;
/// Frames shown in each page's strip.
const STRIP_FRAMES: [usize; 5] = [3, 8, 13, 18, 23];

/// One rendered frame: one character per column and the style fingerprint
/// of each row.
struct Frame {
    grid: Vec<Vec<char>>,
    styles: Vec<String>,
}

static PAGES: OnceLock<Result<Vec<String>, String>> = OnceLock::new();
static CACHED_FRAMES: OnceLock<Result<HashMap<String, Vec<Frame>>, String>> = OnceLock::new();

/// Every page name the binary reports.
fn all_pages() -> Result<&'static [String], Box<dyn Error>> {
    let cached = PAGES.get_or_init(|| {
        let output = Command::new(env!("CARGO_BIN_EXE_demo_showcase"))
            .arg("--list-sections")
            .output()
            .map_err(|err| format!("failed to run demo_showcase --list-sections: {err}"))?;
        if !output.status.success() {
            return Err("--list-sections failed".to_string());
        }
        let pages: Vec<String> = String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(ToString::to_string)
            .collect();
        if pages.is_empty() {
            return Err(
                "--list-sections returned nothing, so this file would check nothing".to_string(),
            );
        }
        Ok(pages)
    });
    match cached {
        Ok(pages) => Ok(pages.as_slice()),
        Err(err) => Err(err.clone().into()),
    }
}

/// Render one page for [`FRAMES`] frames and return them in order.
fn render_page_frames(page: &str) -> Result<Vec<Frame>, String> {
    let frames = FRAMES.to_string();
    let output = Command::new(env!("CARGO_BIN_EXE_demo_showcase"))
        .args([
            "--headless",
            "--headless-frames-json",
            "--max-frames",
            frames.as_str(),
            "--headless-size",
            PAGE_SIZE,
            "--section",
            page,
        ])
        .output()
        .map_err(|err| format!("failed to execute demo_showcase on page {page}: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "demo_showcase exited {} on page {page}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let json: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|err| format!("page {page}: invalid JSON dump: {err}"))?;
    let strings = |value: &serde_json::Value| -> Option<Vec<String>> {
        value
            .as_array()?
            .iter()
            .map(|item| item.as_str().map(ToString::to_string))
            .collect()
    };
    json["frames"]
        .as_array()
        .ok_or_else(|| format!("page {page}: the dump has no frames array"))?
        .iter()
        .map(|frame| {
            Ok(Frame {
                grid: strings(&frame["grid"])
                    .ok_or_else(|| "a frame has no grid".to_string())?
                    .iter()
                    .map(|row| row.chars().collect())
                    .collect(),
                styles: strings(&frame["row_styles"])
                    .ok_or_else(|| "a frame has no row_styles".to_string())?,
            })
        })
        .collect()
}

/// Return the cached [`FRAMES`]-frame render for `page`, shared across tests in this target.
fn page_frames(page: &str) -> Result<&'static [Frame], Box<dyn Error>> {
    let pages = all_pages()?;
    let cached = CACHED_FRAMES.get_or_init(|| {
        let mut by_page = HashMap::with_capacity(pages.len());
        for name in pages {
            by_page.insert(name.clone(), render_page_frames(name)?);
        }
        Ok(by_page)
    });
    match cached {
        Ok(by_page) => by_page
            .get(page)
            .map(Vec::as_slice)
            .ok_or_else(|| format!("missing cached frames for page {page}").into()),
        Err(err) => Err(err.clone().into()),
    }
}

/// One one-frame pop: the frame, the row, and the column (`None` for a style
/// flash of the whole row).
type Pop = (usize, usize, Option<usize>);

/// Whether `middle` differs from both sides while the sides agree.
fn pops<T: PartialEq>(before: &T, middle: &T, after: &T) -> bool {
    before == after && middle != before
}

/// Every one-frame pop in `frames` after the settle frames.
fn one_frame_pops(frames: &[Frame]) -> Vec<Pop> {
    let mut found = Vec::new();
    for (index, window) in frames.windows(3).enumerate() {
        let middle = index + 1;
        let [before, frame, after] = window else {
            continue;
        };
        if middle <= SETTLE {
            continue;
        }
        for (row, cells) in frame.grid.iter().enumerate() {
            let (Some(b), Some(a)) = (before.grid.get(row), after.grid.get(row)) else {
                continue;
            };
            for (column, cell) in cells.iter().enumerate() {
                if let (Some(bc), Some(ac)) = (b.get(column), a.get(column))
                    && pops(bc, cell, ac)
                {
                    found.push((middle, row, Some(column)));
                }
            }
            if let (Some(bs), Some(fs), Some(as_)) = (
                before.styles.get(row),
                frame.styles.get(row),
                after.styles.get(row),
            ) && pops(bs, fs, as_)
            {
                found.push((middle, row, None));
            }
        }
    }
    found
}

#[test]
fn no_page_flashes_for_one_frame() -> TestResult {
    let pages = all_pages()?;
    let mut failures = Vec::new();
    for page in pages {
        let frames = page_frames(page)?;
        assert_eq!(
            frames.len(),
            FRAMES,
            "page {page} rendered the wrong frame count"
        );
        for (frame, row, column) in one_frame_pops(frames) {
            let text = |index: usize| -> String {
                frames
                    .get(index)
                    .and_then(|f| f.grid.get(row))
                    .map_or_else(String::new, |cells| cells.iter().collect())
            };
            let place = column.map_or_else(|| "style".to_string(), |c| format!("column {c}"));
            failures.push(format!(
                "page {page}, frame {frame}, row {row}, {place}: {:?} -> {:?} -> {:?}",
                text(frame - 1),
                text(frame),
                text(frame + 1)
            ));
        }
    }
    assert!(!pages.is_empty(), "no pages were checked");
    assert!(
        failures.is_empty(),
        "{} one-frame pops:\n{}",
        failures.len(),
        failures.join("\n")
    );
    Ok(())
}

#[test]
fn every_page_writes_a_frame_strip() -> TestResult {
    let pages = all_pages()?;
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("demo-frames");
    std::fs::create_dir_all(&dir)?;
    let mut last_rows = Vec::new();
    for page in pages {
        let frames = page_frames(page)?;
        let mut strip = format!("page {page}, size {PAGE_SIZE}, frames {STRIP_FRAMES:?}\n");
        for index in STRIP_FRAMES {
            let frame = frames
                .get(index)
                .ok_or_else(|| format!("page {page} has no frame {index}"))?;
            writeln!(strip, "--- frame {index} ---")?;
            for row in &frame.grid {
                writeln!(strip, "{}", row.iter().collect::<String>().trim_end())?;
            }
        }
        let path = dir.join(format!("{page}.txt"));
        std::fs::write(&path, &strip)?;
        let written = std::fs::read_to_string(&path)?;
        assert_eq!(
            written.matches("--- frame ").count(),
            STRIP_FRAMES.len(),
            "strip for {page} at {} has the wrong frame count",
            path.display()
        );
        assert!(
            written.starts_with(&format!("page {page},")),
            "strip for {page} lacks its header"
        );
        let last = frames
            .get(FRAMES - 1)
            .ok_or("no last frame")?
            .grid
            .iter()
            .map(|row| row.iter().collect::<String>())
            .collect::<Vec<_>>()
            .join("\n");
        last_rows.push(last);
    }
    last_rows.sort();
    last_rows.dedup();
    assert_eq!(
        last_rows.len(),
        pages.len(),
        "two pages ended on the same frame, so a strip shows another page's content"
    );
    Ok(())
}
