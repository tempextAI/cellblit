//! Retained `OpenTUI` demo regression harness.
//!
//! This is the Rust-native parity harness for the upstream
//! `packages/examples/src/opentui-demo.ts` acceptance surface. It intentionally
//! does not claim that the TypeScript file can run unchanged against this crate;
//! that requires a JS/FFI `@opentui/core` binding layer. Instead, this test locks
//! the retained API behaviors that the demo depends on: renderer sizing and
//! background setup, text styling, boxes/borders, z-index order, first-match id
//! lookup/removal, handle identity for duplicate-id trees, position mutation,
//! color helpers, and frame-callback cleanup.

mod common;

use common::visibility::assert_visible;
use cellblit::cell::CellContent;
use cellblit::retained::{
    BoxBorderStyle, BoxRenderable, BoxWidgetOptions, CliRendererConfig, Renderable,
    RenderableOptions, TextRenderable, create_headless_renderer_with_config,
};
use cellblit::{OptimizedBuffer, Rgba, rgb_to_hex};
use serde_json::json;

const WIDTH: u32 = 64;
const HEIGHT: u32 = 20;

fn cell_char(buffer: &OptimizedBuffer, x: u32, y: u32) -> char {
    match buffer.get(x, y).map(|cell| cell.content) {
        Some(CellContent::Char(c)) => c,
        Some(CellContent::Empty | CellContent::Continuation) | None => ' ',
        Some(CellContent::Grapheme(_)) => '�',
    }
}

fn rows(buffer: &OptimizedBuffer, start: u32, end: u32) -> Vec<String> {
    (start..end)
        .map(|y| {
            let row: String = (0..buffer.width())
                .map(|x| cell_char(buffer, x, y))
                .collect();
            row.trim_end().to_string()
        })
        .collect()
}

fn sample_cell(buffer: &OptimizedBuffer, x: u32, y: u32) -> serde_json::Value {
    let cell = buffer.get(x, y).expect("sample coordinate in bounds");
    json!({
        "x": x,
        "y": y,
        "content": cell_char(buffer, x, y).to_string(),
        "fg": rgb_to_hex(cell.fg),
        "bg": rgb_to_hex(cell.bg),
        "bold": cell.attributes.contains(cellblit::TextAttributes::BOLD),
        "italic": cell.attributes.contains(cellblit::TextAttributes::ITALIC),
        "underline": cell.attributes.contains(cellblit::TextAttributes::UNDERLINE),
    })
}

fn text(id: &str, content: &str, left: i32, top: i32, fg: impl Into<Rgba>) -> TextRenderable {
    TextRenderable::new(
        id,
        content,
        RenderableOptions {
            left,
            top,
            fg: Some(fg.into()),
            z_index: 10,
            ..Default::default()
        },
    )
}

fn box_renderable(
    id: &str,
    left: i32,
    top: i32,
    width: u32,
    height: u32,
    border_style: BoxBorderStyle,
    title: Option<&str>,
) -> BoxRenderable {
    BoxRenderable::new(
        id,
        RenderableOptions {
            left,
            top,
            width: Some(width),
            height: Some(height),
            z_index: 0,
            ..Default::default()
        },
        BoxWidgetOptions {
            border: !matches!(border_style, BoxBorderStyle::None),
            border_style,
            border_color: Some(Rgba::WHITE),
            background_color: Some(Rgba::from("#3336")),
            should_fill: true,
            title: title.map(str::to_string),
            ..Default::default()
        },
    )
}

fn render_tab(name: &str) -> serde_json::Value {
    let background_color = Rgba::from("#000028");
    let mut renderer = create_headless_renderer_with_config(CliRendererConfig {
        width: WIDTH,
        height: HEIGHT,
        background_color,
        ..CliRendererConfig::default()
    });
    renderer.start().expect("headless start is no-op");

    match name {
        "text" => {
            renderer.root().add(Box::new(TextRenderable::new(
                "text-title",
                "Text Styling & Color Gradients",
                RenderableOptions {
                    left: 4,
                    top: 2,
                    fg: Some(Rgba::from("#ffff00")),
                    bold: true,
                    underline: true,
                    z_index: 10,
                    ..Default::default()
                },
            )));
            renderer.root().add(Box::new(TextRenderable::new(
                "attr-combined",
                "Bold + Italic + Underline",
                RenderableOptions {
                    left: 4,
                    top: 4,
                    fg: Some(Rgba::from("#ff6464")),
                    bold: true,
                    italic: true,
                    underline: true,
                    z_index: 10,
                    ..Default::default()
                },
            )));
            for i in 0..12 {
                let hue = (i as f32 / 12.0) * 360.0;
                renderer.root().add(Box::new(text(
                    &format!("gradient-{i}"),
                    "█",
                    4 + i,
                    6,
                    cellblit::hsv_to_rgb(hue, 1.0, 1.0),
                )));
            }
        }
        "basics" => {
            renderer.root().add(Box::new(text(
                "title",
                "Basic CLI Renderer Demo",
                4,
                1,
                "#ffff00",
            )));
            renderer.root().add(Box::new(box_renderable(
                "box1",
                4,
                4,
                18,
                6,
                BoxBorderStyle::Single,
                Some("Simple Box"),
            )));
            renderer
                .root()
                .add(Box::new(text("inside", "inside", 7, 7, "white")));
        }
        "borders" => {
            let styles = [
                ("single", BoxBorderStyle::Single),
                ("double", BoxBorderStyle::Double),
                ("round", BoxBorderStyle::Round),
                ("bold", BoxBorderStyle::Bold),
                ("ascii", BoxBorderStyle::Ascii),
            ];
            for (idx, (label, style)) in styles.into_iter().enumerate() {
                let y = 1 + (idx as i32 * 3);
                renderer.root().add(Box::new(box_renderable(
                    label,
                    2,
                    y,
                    16,
                    3,
                    style,
                    Some(label),
                )));
            }
        }
        "zindex" => {
            renderer.root().add(Box::new(TextRenderable::new(
                "low",
                "LOW",
                RenderableOptions {
                    left: 5,
                    top: 5,
                    fg: Some(Rgba::from("red")),
                    z_index: 0,
                    ..Default::default()
                },
            )));
            renderer.root().add(Box::new(TextRenderable::new(
                "high",
                "HIGH",
                RenderableOptions {
                    left: 5,
                    top: 5,
                    fg: Some(Rgba::from("lime")),
                    z_index: 10,
                    ..Default::default()
                },
            )));
        }
        "mutation" => {
            renderer
                .root()
                .add(Box::new(text("pixel", "A", 4, 4, "#abc")));
            let first_duplicate = text("duplicate", "first", 4, 6, "white");
            let first_duplicate_handle = first_duplicate.handle();
            let second_duplicate = text("duplicate", "second", 4, 7, "white");
            let second_duplicate_handle = second_duplicate.handle();
            renderer.root().add_with_handle(Box::new(first_duplicate));
            renderer.root().add_with_handle(Box::new(second_duplicate));
            if let Some(pixel) = renderer.root().get_renderable_mut("pixel") {
                pixel.set_position(8, 4);
            }
            assert_eq!(
                renderer
                    .root()
                    .get_renderable_by_handle(first_duplicate_handle)
                    .map(Renderable::id),
                Some("duplicate")
            );
            assert!(renderer.root().remove_handle(second_duplicate_handle));
        }
        "callbacks" => {
            let calls = std::rc::Rc::new(std::cell::Cell::new(0));
            let callback_calls = std::rc::Rc::clone(&calls);
            renderer.set_frame_callback(move |_| callback_calls.set(callback_calls.get() + 1));
            renderer
                .root()
                .add(Box::new(text("cb", "callback", 4, 4, "#0f08")));
            let _ = renderer.render_frame_headless();
            renderer.clear_frame_callbacks();
            renderer.root().add(Box::new(text(
                "count",
                &format!("calls={}", calls.get()),
                4,
                6,
                "brightcyan",
            )));
        }
        other => panic!("unknown tab {other}"),
    }

    let buffer = renderer.render_frame_headless();

    if name == "zindex" {
        // The z-index-10 "HIGH" text fully occludes the z-index-0 "LOW" text
        // at the same (5, 5) origin, so the visible rect is exactly the
        // 4-wide, 1-tall "HIGH" glyphs — confirmed against the tab builder
        // above (left: 5, top: 5 for both texts).
        assert_visible(buffer, 5, 5, 4, 1, background_color);
    }

    json!({
        "tab": name,
        "size": [buffer.width(), buffer.height()],
        "rows": rows(buffer, 0, 12),
        "samples": [
            sample_cell(buffer, 4, 2),
            sample_cell(buffer, 5, 5),
            sample_cell(buffer, 8, 4),
        ],
    })
}

#[test]
fn retained_demo_tabs_snapshot() {
    let mut snapshot = json!({
        "upstream_demo": "packages/examples/src/opentui-demo.ts",
        "upstream_head": "da5507e1b3d637b946a12b71fb47d112b5d38393",
        "tabs": [
            render_tab("text"),
            render_tab("basics"),
            render_tab("borders"),
            render_tab("zindex"),
            render_tab("mutation"),
            render_tab("callbacks"),
        ],
        "documented_divergences": [
            "Rust harness ports the retained demo semantics; it does not execute TypeScript imports without a JS/FFI package.",
            "Rust keeps remove(id) as first direct id match for compatibility; RenderableHandle provides explicit object-identity removal for duplicate-id trees.",
            "The Rust crate exposes only snake_case names: create_cli_renderer(width, height) plus CliRendererConfig helpers. The camelCase JavaScript surface belongs to the planned TypeScript compatibility layer.",
        ],
    });

    // Sorted keys printed by serde_json give the same text whether or not a
    // workspace turns on serde_json's preserve_order or arbitrary_precision.
    snapshot.sort_all_objects();

    assert_eq!(snapshot["tabs"][0]["tab"], "text");
    assert_eq!(snapshot["tabs"][0]["size"], json!([WIDTH, HEIGHT]));
    assert_eq!(
        snapshot["tabs"][0]["rows"][2],
        "    Text Styling & Color Gradients"
    );
    assert_eq!(snapshot["tabs"][0]["samples"][0]["content"], "T");
    assert_eq!(snapshot["tabs"][0]["samples"][0]["fg"], "#ffff00");
    assert_eq!(snapshot["tabs"][0]["samples"][0]["bold"], json!(true));
    assert_eq!(snapshot["tabs"][0]["samples"][0]["underline"], json!(true));

    assert_eq!(snapshot["tabs"][1]["tab"], "basics");
    assert_eq!(snapshot["tabs"][1]["rows"][4], "    ┌─Simple Box─────┐");
    assert_eq!(snapshot["tabs"][1]["rows"][7], "    │  inside        │");

    assert_eq!(snapshot["tabs"][2]["tab"], "borders");
    assert_eq!(snapshot["tabs"][2]["rows"][1], "  ┌─single───────┐");
    assert_eq!(snapshot["tabs"][2]["rows"][4], "  ╔═double═══════╗");
    assert_eq!(snapshot["tabs"][2]["rows"][7], "  ╭─round────────╮");
    assert_eq!(snapshot["tabs"][2]["rows"][10], "  ┏━bold━━━━━━━━━┓");

    assert_eq!(snapshot["tabs"][3]["tab"], "zindex");
    assert_eq!(snapshot["tabs"][3]["rows"][5], "     HIGH");
    assert_eq!(snapshot["tabs"][3]["samples"][1]["content"], "H");
    assert_eq!(snapshot["tabs"][3]["samples"][1]["fg"], "#00ff00");

    assert_eq!(snapshot["tabs"][4]["tab"], "mutation");
    assert_eq!(snapshot["tabs"][4]["rows"][4], "        A");
    assert_eq!(snapshot["tabs"][4]["rows"][6], "    first");
    assert_eq!(snapshot["tabs"][4]["rows"][7], "");
    assert_eq!(snapshot["tabs"][4]["samples"][2]["fg"], "#aabbcc");

    assert_eq!(snapshot["tabs"][5]["tab"], "callbacks");
    assert_eq!(snapshot["tabs"][5]["rows"][4], "    callback");
    assert_eq!(snapshot["tabs"][5]["rows"][6], "    calls=1");

    insta::assert_snapshot!("retained_demo_tabs", format!("{snapshot:#}"));
}
