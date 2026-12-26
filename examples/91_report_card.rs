//! Demo 91: Report cards for command-line tools (`cellblit::report`).
//!
//! A pretend analyzer runs five stages. In a terminal, a two-row stage strip
//! redraws in place while the run goes, and the tab gets the same progress
//! through `Terminal::set_progress` (OSC 7501 in `GenTerm`, OSC 9;4 in
//! Ghostty). At the end the result card is printed into the normal output,
//! followed by the plain summary for copy and logs. Piped or redirected, the
//! demo prints the plain-text forms only.
//!
//! Run with: cargo run --example `91_report_card`
//! Plain form: cargo run --example `91_report_card` | cat
//! Scripted check: cargo run --example `91_report_card` -- --headless

use cellblit as opentui;
use opentui::ansi::ColorMode;
use opentui::ansi::status::{ProgramState, StatusReport};
use opentui::report::{
    ReportItem, ReportTheme, ResultCard, Severity, SeverityCount, Stage, StageState, StageStrip,
    Verdict, write_cells,
};
use opentui::terminal::{Terminal, terminal_size};
use opentui::{OptimizedBuffer, Rgba};
use std::io::{self, IsTerminal, Write};
use std::thread;
use std::time::Duration;

const STAGES: [&str; 5] = ["discover", "parse", "analyze", "secrets", "report"];

fn strip_at(step: usize, percent: u8) -> StageStrip {
    let stages = STAGES
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let stage = Stage::new(*name);
            match index.cmp(&step) {
                std::cmp::Ordering::Less => stage.with_state(StageState::Done),
                std::cmp::Ordering::Equal => {
                    stage.with_state(StageState::Running).with_percent(percent)
                }
                std::cmp::Ordering::Greater => stage,
            }
        })
        .collect();
    StageStrip {
        title: "analyzer".to_owned(),
        stages,
    }
}

fn finished_strip() -> StageStrip {
    StageStrip {
        title: "analyzer".to_owned(),
        stages: STAGES
            .iter()
            .map(|name| Stage::new(*name).with_state(StageState::Done))
            .collect(),
    }
}

fn card() -> ResultCard {
    let count = |severity, count, baseline| SeverityCount {
        severity,
        count,
        baseline: Some(baseline),
    };
    ResultCard {
        title: "static-audit check .".to_owned(),
        verdict: Verdict::Fail,
        counts: vec![
            count(Severity::Critical, 0, 0),
            count(Severity::High, 1, 1),
            count(Severity::Medium, 301, 302),
            count(Severity::Low, 146, 145),
        ],
        series: vec![512, 498, 471, 460, 452, 453, 453, 448],
        top: vec![
            ReportItem {
                severity: Severity::High,
                location: "Cargo.toml:12".to_owned(),
                message: "optional-graphics-crate resolves from an unapproved registry".to_owned(),
            },
            ReportItem {
                severity: Severity::Medium,
                location: "src/renderer/mod.rs:1".to_owned(),
                message: "File exceeds 800 lines (5096 lines)".to_owned(),
            },
        ],
    }
}

fn width() -> u32 {
    terminal_size()
        .map_or(80, |(w, _)| u32::from(w))
        .clamp(24, 100)
}

fn run_terminal() -> io::Result<()> {
    let width = width();
    let theme = ReportTheme::default();
    let color_mode = ColorMode::from(opentui::terminal::Capabilities::detect().color);
    let mut out = io::stdout();
    let mut status = Terminal::new(io::stdout());
    let mut buffer = OptimizedBuffer::new(width, StageStrip::HEIGHT);
    let mut first = true;
    for step in 0..STAGES.len() {
        for percent in (0..=100u8).step_by(20) {
            let strip = strip_at(step, percent);
            buffer.clear(Rgba::TRANSPARENT);
            strip.draw(&mut buffer, 0, 0, width, &theme);
            if !first {
                // Back to the strip's first row and clear both rows.
                write!(out, "\x1b[{}A\x1b[J", StageStrip::HEIGHT)?;
            }
            first = false;
            write_cells(&buffer, 0, StageStrip::HEIGHT, &mut out, color_mode)?;
            status.set_progress(Some(strip.percent()))?;
            thread::sleep(Duration::from_millis(60));
        }
    }
    write!(out, "\x1b[{}A\x1b[J", StageStrip::HEIGHT)?;
    buffer.clear(Rgba::TRANSPARENT);
    finished_strip().draw(&mut buffer, 0, 0, width, &theme);
    write_cells(&buffer, 0, StageStrip::HEIGHT, &mut out, color_mode)?;

    let card = card();
    let mut card_buffer = OptimizedBuffer::new(width, card.height());
    card.draw(&mut card_buffer, 0, 0, width, &theme);
    write_cells(&card_buffer, 0, card.height(), &mut out, color_mode)?;
    write!(out, "{}", card.summary())?;
    out.flush()?;
    status.set_status(&StatusReport::new(ProgramState::Error))?;
    Ok(())
}

fn run_plain() -> io::Result<()> {
    let theme = ReportTheme::default();
    let card = card();
    let mut out = io::stdout().lock();
    write!(out, "{}", finished_strip().to_text(80, &theme))?;
    write!(out, "{}", card.to_text(80, &theme))?;
    write!(out, "{}", card.summary())?;
    out.flush()
}

fn run_headless() -> io::Result<()> {
    let theme = ReportTheme::default();
    let ascii = ReportTheme::ascii();
    let card = card();
    let running = strip_at(2, 40);

    let strip_text = running.to_text(72, &theme);
    let narrow_strip = running.to_text(30, &theme);
    let card_text = card.to_text(72, &theme);
    let narrow_card = card.to_text(36, &theme);
    let ascii_card = card.to_text(72, &ascii);
    let summary = card.summary();
    let svg = card.to_svg(72, 9, 18, &theme);

    for (label, text) in [
        ("strip 72", &strip_text),
        ("strip 30", &narrow_strip),
        ("card 72", &card_text),
        ("card 36", &narrow_card),
        ("card 72 ascii", &ascii_card),
        ("summary", &summary),
    ] {
        println!("-- {label}");
        print!("{text}");
    }
    println!("-- svg: {} bytes", svg.len());

    let fits = |text: &str, width: usize| {
        text.lines()
            .all(|line| opentui::unicode::display_width(line) <= width)
    };
    let checks = [
        (
            "strip is two rows and shows the running stage with its percent",
            strip_text.lines().count() == 2 && strip_text.contains("analyze 40%"),
        ),
        (
            "overall progress is 48% (two stages done, the third at 40%)",
            running.percent() == 48 && strip_text.contains(" 2/5  48%"),
        ),
        (
            "a narrow strip falls back to glyphs and the running name",
            narrow_strip.contains("✓✓●○○") && fits(&narrow_strip, 30),
        ),
        (
            "the card has height() rows and fits its width",
            card_text.lines().count() == card.height() as usize
                && fits(&card_text, 72)
                && fits(&narrow_card, 36),
        ),
        (
            "the card shows the verdict, the total and the change",
            card_text.contains("FAIL") && card_text.contains("448 findings   = vs baseline"),
        ),
        (
            "per-severity changes are signed",
            card_text.contains("+1") && card_text.contains("-1"),
        ),
        (
            "long items are cut to the width with an ellipsis",
            narrow_card.contains('…'),
        ),
        ("the ASCII card uses ASCII only", ascii_card.is_ascii()),
        (
            "the summary names the verdict, counts and change",
            summary.starts_with(
                "static-audit check .: FAIL, 448 findings (1 high, 301 medium, 146 low), = vs baseline",
            ),
        ),
        (
            "the SVG is one document with the card's text on the grid",
            svg.starts_with("<svg ")
                && svg.trim_end().ends_with("</svg>")
                && svg.contains(">F</tspan>")
                && svg.contains("width=\"648\""),
        ),
    ];
    let mut ok = true;
    for (label, passed) in checks {
        println!("{} {label}", if passed { "PASS" } else { "FAIL" });
        ok &= passed;
    }
    if ok {
        Ok(())
    } else {
        Err(io::Error::other("report card headless check failed"))
    }
}

fn main() -> io::Result<()> {
    if std::env::args().any(|arg| arg == "--headless") {
        run_headless()
    } else if io::stdout().is_terminal() {
        run_terminal()
    } else {
        run_plain()
    }
}
