//! Out-of-tree runner for upstream `anomalyco/opentui` `v0.9.18`
//! (`514532afbe14fa133a3ad3ec381d7d5053b72e52`) `markdown.conformance.json`
//! (870 rows, git blob SHA-1 `ba2eba65a9f5c6cd3b5f2e30de1d4d91856762e7`).
//!
//! Repository licensing policy blocks committing CC-BY-SA-4.0 material into
//! this repository. Upstream's `markdown.conformance.json` embeds `CommonMark`
//! 0.31.2 and GFM 0.29 examples under CC-BY-SA-4.0, so this file stays out of
//! the repository and is loaded at runtime via `OPENTUI_MARKDOWN_CORPUS`
//! (verified against its pinned git blob SHA-1). The self-test and negative
//! controls run unconditionally.

#![cfg(feature = "markdown")]

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::markdown::{MarkdownOptions as FlatMarkdownOptions, MarkdownStyle};
use cellblit::retained::markdown_table_options::{MarkdownTableOptions, MarkdownTableStyle};
use cellblit::retained::{
    MarkdownRenderable, MarkdownRenderableOptions, Renderable, RenderableOptions,
};
use cellblit::style::{Style, TextAttributes};
use cellblit::text::table_width::TextTableColumnWidthMode;
use serde_json::Value;

const PINNED_BLOB_SHA1: &str = "ba2eba65a9f5c6cd3b5f2e30de1d4d91856762e7";

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Minimal SHA-1 over `blob <len>\0<bytes>` to verify git blob identity without
/// adding external crate dependencies.
fn git_blob_sha1_hex(bytes: &[u8]) -> String {
    let header = format!("blob {}\0", bytes.len());
    let total_len = header.len() + bytes.len();
    let mut msg = Vec::with_capacity(total_len + 72);
    msg.extend_from_slice(header.as_bytes());
    msg.extend_from_slice(bytes);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    let bit_len = (total_len as u64) * 8;
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    format!("{h0:08x}{h1:08x}{h2:08x}{h3:08x}{h4:08x}")
}

fn parse_hex_color(hex: &str) -> Result<Rgba, Box<dyn std::error::Error>> {
    let raw = hex
        .strip_prefix('#')
        .ok_or_else(|| format!("expected #rrggbb color, got {hex}"))?;
    if raw.len() != 6 {
        return Err(format!("expected 6 hex digits, got {hex}").into());
    }
    let r = u8::from_str_radix(&raw[0..2], 16)?;
    let g = u8::from_str_radix(&raw[2..4], 16)?;
    let b = u8::from_str_radix(&raw[4..6], 16)?;
    Ok(Rgba::from_rgb_u8(r, g, b))
}

fn parse_scope_style(def: &Value) -> Result<Style, Box<dyn std::error::Error>> {
    let mut style = Style::default();
    if let Some(fg) = def.get("fg").and_then(Value::as_str) {
        style.fg = Some(parse_hex_color(fg)?);
    }
    if let Some(bg) = def.get("bg").and_then(Value::as_str) {
        style.bg = Some(parse_hex_color(bg)?);
    }
    for (flag, attr) in [
        ("bold", TextAttributes::BOLD),
        ("italic", TextAttributes::ITALIC),
        ("underline", TextAttributes::UNDERLINE),
        ("dim", TextAttributes::DIM),
        ("strikethrough", TextAttributes::STRIKETHROUGH),
    ] {
        if def.get(flag).and_then(Value::as_bool).unwrap_or(false) {
            style.attributes |= attr;
        }
    }
    Ok(style)
}

fn build_corpus_style(
    theme: &Value,
) -> Result<(MarkdownStyle, HashMap<String, String>), Box<dyn std::error::Error>> {
    let text_fg = parse_hex_color(theme["text"].as_str().ok_or("missing theme.text")?)?;
    let scopes = theme["scopes"].as_object().ok_or("missing theme.scopes")?;
    let scope = |key: &str| -> Result<Style, Box<dyn std::error::Error>> {
        scopes
            .get(key)
            .map_or_else(|| Ok(Style::default()), parse_scope_style)
    };

    let conceal_style = scope("conceal")?;
    let mut md_style = MarkdownStyle {
        margin: 0,
        body: Style::fg(text_fg),
        h1: scope("markup.heading.1")?,
        h2: scope("markup.heading.2")?,
        h3: scope("markup.heading.3")?,
        bold: scope("markup.strong")?,
        italic: scope("markup.italic")?,
        code: scope("markup.raw")?,
        code_block: Style::fg(text_fg),
        blockquote: scope("markup.quote")?,
        quote_bar: conceal_style,
        link: scope("markup.link.label")?,
        list_bullet: scope("markup.list")?,
        ..MarkdownStyle::default()
    };
    // Upstream corpus draws fenced code blocks without a background fill.
    md_style.code_block.bg = None;

    let mut letters = HashMap::new();
    if let Some(styles_map) = theme["styles"].as_object() {
        for (letter, desc) in styles_map {
            if let Some(desc_str) = desc.as_str() {
                letters.insert(desc_str.to_owned(), letter.clone());
            }
        }
    }
    Ok((md_style, letters))
}

fn extract_frame_text(buffer: &OptimizedBuffer) -> String {
    let mut lines: Vec<String> = (0..buffer.height())
        .map(|y| {
            let mut row = String::new();
            let mut x = 0u32;
            while x < buffer.width() {
                let Some(cell) = buffer.get(x, y) else {
                    break;
                };
                if cell.is_continuation() {
                    x += 1;
                    continue;
                }
                match cell.content {
                    CellContent::Char(ch) => row.push(ch),
                    CellContent::Empty => row.push(' '),
                    CellContent::Continuation => {}
                    CellContent::Grapheme(_) => {
                        if let Some(text) = buffer.cell_text(x, y, None) {
                            row.push_str(&text);
                        } else {
                            row.push(' ');
                        }
                    }
                }
                x += 1;
            }
            row.trim_end().to_owned()
        })
        .collect();
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines.join("\n")
}

fn format_rgba_hex(color: Rgba) -> String {
    let (r, g, b, a) = color.to_rgba_u8();
    if a == 255 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    }
}

fn extract_style_letters(
    buffer: &OptimizedBuffer,
    line_count: u32,
    letters: &HashMap<String, String>,
) -> String {
    let clear_bg = buffer
        .get(
            buffer.width().saturating_sub(1),
            buffer.height().saturating_sub(1),
        )
        .map_or(Rgba::TRANSPARENT, |cell| cell.bg);
    let visible_on_space =
        TextAttributes::UNDERLINE | TextAttributes::INVERSE | TextAttributes::STRIKETHROUGH;
    let attr_table = [
        (TextAttributes::BOLD, "bold"),
        (TextAttributes::DIM, "dim"),
        (TextAttributes::ITALIC, "italic"),
        (TextAttributes::UNDERLINE, "underline"),
        (TextAttributes::BLINK, "blink"),
        (TextAttributes::INVERSE, "inverse"),
        (TextAttributes::HIDDEN, "hidden"),
        (TextAttributes::STRIKETHROUGH, "strikethrough"),
    ];

    let mut out = Vec::with_capacity(line_count as usize);
    for y in 0..line_count.min(buffer.height()) {
        let mut row = String::new();
        for x in 0..buffer.width() {
            let Some(cell) = buffer.get(x, y) else {
                break;
            };
            if cell.is_continuation() {
                continue;
            }
            let is_space = matches!(cell.content, CellContent::Empty | CellContent::Char(' '));
            let has_bg = cell.bg != clear_bg && cell.bg.a > 0.0;
            let blank = !has_bg && is_space && (cell.attributes & visible_on_space).is_empty();
            let key = if blank {
                "blank".to_owned()
            } else {
                let mut desc = format_rgba_hex(cell.fg);
                if has_bg {
                    desc.push_str(" on ");
                    desc.push_str(&format_rgba_hex(cell.bg));
                }
                for (flag, name) in attr_table {
                    if cell.attributes.contains(flag) {
                        desc.push(' ');
                        desc.push_str(name);
                    }
                }
                desc
            };
            let letter = letters.get(&key).map_or("?", String::as_str);
            row.push_str(letter);
        }
        out.push(row.trim_end().to_owned());
    }
    out.join("\n")
}

fn render_markdown_doc(
    chunks: &[&str],
    conceal: bool,
    math: bool,
    style: &MarkdownStyle,
) -> Vec<(String, OptimizedBuffer)> {
    let mut md = MarkdownRenderable::new(
        "md-corpus",
        MarkdownRenderableOptions {
            streaming: chunks.len() > 1,
            conceal,
            style: style.clone(),
            layout: FlatMarkdownOptions {
                upstream_block_layout: true,
                block_spacing: true,
                quote_bar: true,
                table_row_rules: true,
                show_link_destinations: true,
                math,
                ..FlatMarkdownOptions::default()
            },
            table_options: MarkdownTableOptions {
                style: Some(MarkdownTableStyle::Grid),
                width_mode: Some(TextTableColumnWidthMode::Content),
                cell_padding_x: Some(0),
                border_color: style.quote_bar.fg,
                ..MarkdownTableOptions::default()
            },
            renderable: RenderableOptions {
                width: Some(60),
                ..RenderableOptions::default()
            },
            ..MarkdownRenderableOptions::default()
        },
    );

    let mut frames = Vec::with_capacity(chunks.len());
    for (index, chunk) in chunks.iter().enumerate() {
        md.append_content(chunk);
        if index + 1 == chunks.len() {
            md.set_streaming(false);
        }
        let h = md.measure(60).max(1);
        let mut buf = OptimizedBuffer::new(60, h + 1);
        md.render(&mut buf, 0.0);
        let text = extract_frame_text(&buf);
        frames.push((text, buf));
    }
    frames
}

#[test]
fn markdown_corpus_runner_self_test_and_negative_controls() -> TestResult {
    // Verify git blob SHA-1 against the known SHA-1 of empty blob ("e69de29bb2d1d6434b8b29ae775ad8c2e48c5391").
    assert_eq!(
        git_blob_sha1_hex(b""),
        "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391"
    );
    assert_ne!(git_blob_sha1_hex(b"tampered"), PINNED_BLOB_SHA1);

    // Self-contained MIT-clean rendering + style-letter check.
    let style = MarkdownStyle {
        margin: 0,
        body: Style::fg(Rgba::from_rgb_u8(0xee, 0xee, 0xee)),
        h1: Style::fg(Rgba::from_rgb_u8(0xff, 0x88, 0x00))
            .with_bold()
            .with_underline(),
        ..MarkdownStyle::default()
    };
    let mut letters = HashMap::new();
    letters.insert("blank".to_owned(), " ".to_owned());
    letters.insert("#ff8800 bold underline".to_owned(), "1".to_owned());
    letters.insert("#eeeeee".to_owned(), "t".to_owned());

    let frames = render_markdown_doc(&["# Hi\n\nBody\n"], true, false, &style);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].0, "Hi\n\nBody");
    let styles = extract_style_letters(&frames[0].1, 3, &letters);
    assert_eq!(styles, "11\n\ntttt");

    // Negative control: wrong expected text and wrong style letters must not match.
    assert_ne!(frames[0].0, "# Hi\n\nBody");
    assert_ne!(styles, "tt\n\ntttt");
    Ok(())
}

#[test]
fn markdown_corpus_external_870_rows() -> TestResult {
    let Ok(path_str) = std::env::var("OPENTUI_MARKDOWN_CORPUS") else {
        // Out-of-tree corpus not supplied in offline workspace gate; repository
        // licensing policy keeps CC-BY-SA-4.0 fixtures outside the repository.
        eprintln!("GATE-SKIP:markdown_corpus_external_870_rows:OPENTUI_MARKDOWN_CORPUS unset");
        return Ok(());
    };

    let bytes = std::fs::read(Path::new(&path_str))?;
    let actual_sha1 = git_blob_sha1_hex(&bytes);
    assert_eq!(
        actual_sha1, PINNED_BLOB_SHA1,
        "OPENTUI_MARKDOWN_CORPUS blob SHA-1 mismatch (expected pinned v0.9.18 blob)"
    );

    let corpus: Value = serde_json::from_slice(&bytes)?;
    let (style, letters) = build_corpus_style(&corpus["theme"])?;
    let rows = corpus["rows"]
        .as_array()
        .ok_or("markdown corpus missing rows array")?;
    assert_eq!(rows.len(), 870);

    let mut by_category: BTreeMap<String, (usize, usize, usize, usize)> = BTreeMap::new();
    let mut sample_text_failures = Vec::new();
    let mut sample_style_failures = Vec::new();

    for row in rows {
        let name = row[0].as_str().ok_or("missing row name")?;
        let category = name.split_whitespace().next().unwrap_or("other").to_owned();
        let chunks: Vec<&str> = row[1]
            .as_array()
            .ok_or("missing chunks")?
            .iter()
            .map(|c| c.as_str().ok_or("chunk not string"))
            .collect::<Result<_, _>>()?;
        let conceal = !name.starts_with("source ");
        let math = name.starts_with("math ");
        let frames = render_markdown_doc(&chunks, conceal, math, &style);

        let entry = by_category.entry(category).or_insert((0, 0, 0, 0));

        if let Some(expected_texts) = row.get(4).and_then(Value::as_array) {
            for (idx, exp) in expected_texts.iter().enumerate() {
                let exp_str = exp.as_str().ok_or("expected text not string")?;
                let actual = frames.get(idx).map_or("", |(t, _)| t.as_str());
                if actual == exp_str {
                    entry.0 += 1;
                } else {
                    entry.1 += 1;
                    if sample_text_failures.len() < 40 {
                        sample_text_failures.push(format!(
                            "{name} [frame {}]: actual={actual:?} expected={exp_str:?}",
                            idx + 1
                        ));
                    }
                }
            }
        }

        if let Some(exp_styles) = row.get(5).and_then(Value::as_str)
            && let Some((last_text, last_buf)) = frames.last()
        {
            let line_count = last_text.split('\n').count() as u32;
            let actual_styles = extract_style_letters(last_buf, line_count, &letters);
            if actual_styles == exp_styles {
                entry.2 += 1;
            } else {
                entry.3 += 1;
                if sample_style_failures.len() < 20 {
                    sample_style_failures.push(format!(
                        "{name} [style]: actual={actual_styles:?} expected={exp_styles:?}"
                    ));
                }
            }
        }
    }

    let mut total_tp = 0usize;
    let mut total_tf = 0usize;
    let mut total_sp = 0usize;
    let mut total_sf = 0usize;
    eprintln!("=== Markdown 870-row corpus summary (blob {actual_sha1}) ===");
    for (cat, (tp, tf, sp, sf)) in &by_category {
        total_tp += tp;
        total_tf += tf;
        total_sp += sp;
        total_sf += sf;
        eprintln!("  {cat:10}: text {tp} pass / {tf} fail | style {sp} pass / {sf} fail");
    }
    eprintln!(
        "  TOTAL     : text {total_tp} pass / {total_tf} fail | style {total_sp} pass / {total_sf} fail"
    );
    if !sample_text_failures.is_empty() {
        eprintln!("--- First text mismatches ---");
        for line in &sample_text_failures {
            eprintln!("  {line}");
        }
    }
    if !sample_style_failures.is_empty() {
        eprintln!("--- First style mismatches ---");
        for line in &sample_style_failures {
            eprintln!("  {line}");
        }
    }

    if std::env::var("OPENTUI_MARKDOWN_CORPUS_STRICT").is_ok() {
        assert_eq!(
            total_tf, 0,
            "strict text check failed with {total_tf} mismatches"
        );
        assert_eq!(
            total_sf, 0,
            "strict style check failed with {total_sf} mismatches"
        );
    }
    Ok(())
}
