//! Full-JSON snapshot regression for the dual-mode converted demos.
//!
//! These demos (16-44) were upstream `println!` single-mode surfaces with zero
//! live regression coverage — build-tested only. The dual-mode conversion gave
//! each one a deterministic `--headless --headless-dump-json` path. This
//! suite locks that JSON so any unintended change to a demo's rendered state is
//! caught, not silently absorbed. Each demo is snapshot at a fixed 80x24 size so
//! the fixtures are stable across machines.

use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

/// Dual-mode demos whose deterministic headless JSON is snapshot-locked here.
/// Excludes demos already covered elsewhere (02-09/11/15 render+visual+animation
/// snapshots, 07 PTY), the interactive-only baseline (01), and surfaces with no
/// headless mode (`00_launcher`, `22_input_debug`, `43_shader_cube`).
const DUAL_MODE_DEMOS: &[&str] = &[
    "16_layered_diorama",
    "17_markdown",
    "18_qrcode",
    "19_notifications",
    "20_truncation",
    "21_diff",
    "23_leptos_counter",
    "24_console",
    "25_keymap",
    "26_scroll",
    "27_text_table",
    "28_extmarks",
    "29_slider",
    "30_select",
    "31_tabs",
    "32_sticky_scroll",
    "33_split_footer",
    "34_framebuffer",
    "35_ascii_font",
    "36_nested_zindex",
    "37_relative_positioning",
    "38_vnode_composition",
    "39_sprite_particle",
    "40_hast_syntax",
    "41_focus_restore",
    "42_fractal_shader",
    "44_text_node",
    "45_live_state",
    "47_scrollbox_mouse",
    "48_split_mode",
    "49_hit_test",
    "56_input_select_layout",
    "57_mouse_interaction",
    "58_text_selection",
    "59_text_diff",
    "60_full_unicode",
    "61_links",
    "62_markdown_code_blocks",
    "63_wide_grapheme_overlay",
    "64_clipboard_paste",
    "65_terminal_title",
    "66_code_view",
    "67_plugin_slots",
    "68_phong_scene",
    "69_golden_star",
    "70_draggable_cube",
    "71_sprite_animation",
    "72_static_sprite",
    "73_texture_loading",
    "74_physics_2d",
    "75_native_audio",
    "76_audio_capture",
    "77_audio_streaming",
    "78_grayscale_buffer",
    "79_text_wrap",
    "83_surface",
];

static DEMOS_BUILT: OnceLock<Result<(), String>> = OnceLock::new();

fn example_binary_path(example: &str) -> PathBuf {
    let target_dir =
        std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| PathBuf::from("target"), PathBuf::from);
    target_dir
        .join("debug")
        .join("examples")
        .join(format!("{example}{}", std::env::consts::EXE_SUFFIX))
}

fn ensure_demos_built() {
    let result = DEMOS_BUILT.get_or_init(|| {
        let mut args = vec!["build", "--all-features"];
        for demo in DUAL_MODE_DEMOS {
            args.push("--example");
            args.push(demo);
        }
        let output = Command::new("cargo")
            .args(&args)
            .output()
            .expect("failed to execute cargo build");
        if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).into_owned())
        }
    });
    if let Err(stderr) = result {
        panic!("building dual-mode examples failed:\n{stderr}");
    }
}

fn run_headless_json(example: &str) -> serde_json::Value {
    ensure_demos_built();
    let binary = example_binary_path(example);
    let output = Command::new(&binary)
        .args(["--headless", "--headless-dump-json"])
        .args(["--headless-size", "80x24"])
        .output()
        .unwrap_or_else(|err| {
            panic!(
                "failed to execute `{example}` ({}): {err}",
                binary.display()
            )
        });

    assert!(
        output.status.success(),
        "example `{example}` failed with stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let mut json: serde_json::Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|e| panic!("example `{example}` produced invalid JSON: {e}"));

    // The snapshot must read the same whether or not a workspace turns on
    // serde_json's preserve_order or arbitrary_precision. Sort the keys, and
    // keep each number by value rather than by the text the demo printed:
    // 68_phong_scene prints `2.4000`, which arbitrary_precision keeps verbatim.
    json.sort_all_objects();
    let mut pending = vec![&mut json];
    while let Some(value) = pending.pop() {
        match value {
            serde_json::Value::Array(items) => pending.extend(items.iter_mut()),
            serde_json::Value::Object(fields) => pending.extend(fields.values_mut()),
            serde_json::Value::Number(number) => {
                let by_value = number
                    .as_u64()
                    .map(serde_json::Number::from)
                    .or_else(|| number.as_i64().map(serde_json::Number::from))
                    .or_else(|| number.as_f64().and_then(serde_json::Number::from_f64));
                if let Some(by_value) = by_value {
                    *number = by_value;
                }
            }
            _ => {}
        }
    }
    json
}

#[test]
fn dual_mode_demos_headless_snapshot() -> Result<(), Box<dyn std::error::Error>> {
    for demo in DUAL_MODE_DEMOS {
        let json = run_headless_json(demo);
        let size = json
            .get("headless_size")
            .or_else(|| json.get("size"))
            .ok_or_else(|| format!("demo `{demo}` JSON missing headless_size/size object"))?;
        let width = size
            .get("width")
            .or_else(|| size.get("w"))
            .and_then(serde_json::Value::as_u64);
        let height = size
            .get("height")
            .or_else(|| size.get("h"))
            .and_then(serde_json::Value::as_u64);
        assert_eq!(
            (width, height),
            (Some(80), Some(24)),
            "demo `{demo}` must render at the requested 80x24 headless size"
        );
        if *demo == "39_sprite_particle" {
            // A snapshot can lock an empty fountain just as happily as a
            // full one (it did, for two weeks): the demo's own claim is
            // that positive-time frames show live particles
            //.
            let frames = json["frames"].as_array().ok_or("frames array missing")?;
            assert_eq!(
                frames.len(),
                4,
                "39_sprite_particle should capture 4 timeline frames"
            );
            let live = frames.iter().any(|f| {
                f["frame"].as_u64().is_some_and(|n| n > 0)
                    && f["non_space_cells"].as_u64().is_some_and(|n| n > 0)
                    && f["particle_positions"]
                        .as_array()
                        .is_some_and(|p| !p.is_empty())
            });
            assert!(
                live,
                "39_sprite_particle rendered no live particles: {json}"
            );
        }
        if *demo == "20_truncation" {
            // The demo drew the untruncated source text and only computed the
            // ellipsis for its descriptor, so the painted frame showed buffer
            // clipping while break_points advertised an ellipsis
            //. Assert the painted sample row for the
            // first (overflowing) scenario carries the ellipsis and matches the
            // descriptor derived from it, so a regression to clipping-only fails
            // here, not just in the snapshot. The ellipsis is upstream's
            // three-cell "..." (text-buffer-view.zig:181), drawn mid-line.
            let sample_rows = json["sample_rows"]
                .as_array()
                .ok_or("sample_rows missing")?;
            let break_points = json["break_points"]
                .as_array()
                .ok_or("break_points missing")?;
            let row0 = sample_rows
                .first()
                .and_then(serde_json::Value::as_str)
                .ok_or("sample row 0 missing")?;
            assert_eq!(
                row0, "This is a very l...ation is enabled",
                "20_truncation painted an unexpected first truncated row"
            );
            assert!(
                row0.contains("..."),
                "20_truncation painted a clipped row without an ellipsis: {row0:?}"
            );
            let bp0 = break_points
                .first()
                .and_then(serde_json::Value::as_str)
                .ok_or("break point 0 missing")?;
            assert!(
                bp0.contains(row0.trim_end()),
                "20_truncation descriptor {bp0:?} does not describe the painted row {row0:?}"
            );
        }
        insta::assert_snapshot!(format!("dual_mode_{demo}"), format!("{json:#}"));
    }
    Ok(())
}
