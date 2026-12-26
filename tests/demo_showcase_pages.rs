//! Page-by-page validation of the official demo.
//!
//! `tests/demo_showcase_snapshots.rs` covers the demo as a whole: sizes,
//! capability presets, the threaded backend, and the tour. It never opens an
//! individual page, so a page could render nothing, render another page's
//! content, or stop changing entirely without any check failing.
//!
//! This file closes that gap. It asks the binary which pages exist
//! (`--list-sections`) rather than listing them here, so a page added to
//! `Section::ALL` is covered the moment it exists: the snapshot test will fail
//! on the new page because no snapshot has been reviewed for it yet.
//!
//! Each page is checked three ways:
//!
//! 1. it draws something, and something no other page draws,
//! 2. it draws the same thing twice in a row,
//! 3. it still draws what it drew when the snapshot was last reviewed.
//!
//! A deliberate change to how a page looks will fail check 3 for that page.
//! That is the point — run `cargo insta review` and accept the new rendering.
//! A renderer change that affects the frame everywhere will fail it for every
//! page, which is the signal that the change was not as local as it looked.

use std::collections::HashMap;
use std::process::Command;
use std::sync::OnceLock;

/// Buffer size every page is rendered at.
///
/// Fixed rather than taken from the terminal so the snapshots mean the same
/// thing on a developer machine and on CI.
const PAGE_SIZE: &str = "80x24";

static PAGES: OnceLock<Vec<String>> = OnceLock::new();
static CACHED_PAGES: OnceLock<HashMap<String, serde_json::Value>> = OnceLock::new();

/// Run the demo headless on one page and return its parsed JSON dump.
fn render_page_fresh(section: &str) -> serde_json::Value {
    let output = Command::new(env!("CARGO_BIN_EXE_demo_showcase"))
        .args([
            "--headless",
            "--headless-dump-json",
            "--headless-size",
            PAGE_SIZE,
            "--section",
            section,
        ])
        .output()
        .expect("failed to run demo_showcase");

    assert!(
        output.status.success(),
        "demo_showcase exited {} on page {section}, stderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );

    serde_json::from_str(&String::from_utf8_lossy(&output.stdout))
        .expect("demo_showcase did not produce parseable JSON")
}

/// Every page the demo can show, read from the binary rather than hard-coded.
fn all_pages() -> &'static [String] {
    PAGES.get_or_init(|| {
        let output = Command::new(env!("CARGO_BIN_EXE_demo_showcase"))
            .arg("--list-sections")
            .output()
            .expect("failed to run demo_showcase --list-sections");

        assert!(output.status.success(), "--list-sections failed");

        let pages: Vec<String> = String::from_utf8_lossy(&output.stdout)
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(ToString::to_string)
            .collect();

        assert!(
            !pages.is_empty(),
            "--list-sections returned nothing, so this file would validate nothing \
             while still reporting success"
        );
        pages
    })
}

/// Cached first headless render for each page, shared across tests in this target.
fn render_page_cached(section: &str) -> &'static serde_json::Value {
    let cache = CACHED_PAGES.get_or_init(|| {
        all_pages()
            .iter()
            .map(|page| (page.clone(), render_page_fresh(page)))
            .collect()
    });
    cache
        .get(section)
        .unwrap_or_else(|| panic!("missing cached render for page {section}"))
}

/// The part of the dump that describes what a page drew.
fn page_signature(json: &serde_json::Value) -> String {
    let sentinels = &json["sentinels"];
    let mut snapshot = serde_json::json!({
        "section": sentinels["section"],
        "top_bar": sentinels["top_bar"],
        "content_hash": sentinels["content_hash"],
        "occupied_cells": sentinels["occupied_cells"],
        "layout_mode": json["layout_mode"],
        "frames_rendered": json["frames_rendered"],
        "last_dirty_cells": json["last_dirty_cells"],
    });
    // Sorted keys printed by serde_json give the same text whether or not a
    // workspace turns on serde_json's preserve_order or arbitrary_precision.
    snapshot.sort_all_objects();
    format!("{snapshot:#}")
}

/// Every page opens where it was asked to, draws something, and draws
/// something no other page draws.
///
/// The distinctness check is what catches a page whose dispatch is wrong: a
/// page that falls through to another page's drawing code still renders a full
/// screen and would pass any "did it draw" check on its own.
#[test]
fn every_page_renders_its_own_content() -> Result<(), Box<dyn std::error::Error>> {
    let pages = all_pages();
    let mut by_hash: HashMap<String, String> = HashMap::new();

    for page in pages {
        let json = render_page_cached(page);
        let sentinels = &json["sentinels"];

        assert_eq!(
            sentinels["section"].as_str(),
            Some(page.as_str()),
            "--section {page} opened the {:?} page instead",
            sentinels["section"]
        );

        let occupied = sentinels["occupied_cells"]
            .as_u64()
            .ok_or("occupied_cells missing from the dump")?;
        assert!(occupied > 0, "the {page} page drew nothing at {PAGE_SIZE}");

        let hash = sentinels["content_hash"]
            .as_str()
            .ok_or("content_hash missing from the dump")?
            .to_string();

        if let Some(other) = by_hash.insert(hash.clone(), page.clone()) {
            return Err(format!(
                "the {other} and {page} pages rendered the same frame ({hash}), \
                 so at least one of them is not drawing its own content"
            )
            .into());
        }
    }

    assert_eq!(
        by_hash.len(),
        pages.len(),
        "every page should have contributed one distinct rendering"
    );
    Ok(())
}

/// A page renders the same frame when rendered again.
///
/// Without this, the snapshot test below could fail intermittently and be
/// blamed on the renderer rather than on the page being time-dependent.
#[test]
fn every_page_render_is_deterministic() {
    let pages = all_pages();
    assert!(
        !pages.is_empty(),
        "demo showcase must expose at least one page"
    );
    let mut checked = 0usize;
    for page in pages {
        let first = render_page_cached(page);
        let second = render_page_fresh(page);
        assert_eq!(
            first["sentinels"]["content_hash"], second["sentinels"]["content_hash"],
            "the {page} page rendered differently on a second run with the same arguments"
        );
        checked += 1;
    }
    assert_eq!(
        checked,
        pages.len(),
        "every demo showcase page must be checked for determinism"
    );
}

/// Every page still draws what it drew when its snapshot was last reviewed.
///
/// A page with no reviewed snapshot fails here, which is how a newly added
/// page is forced through review instead of being silently uncovered.
#[test]
fn every_page_matches_its_snapshot() {
    let pages = all_pages();
    assert_eq!(pages.first().map(String::as_str), Some("Overview"));

    for page in pages {
        let json = render_page_cached(page);
        let sentinels = &json["sentinels"];
        let expected_top_bar = format!("OpenTUIShowcase{page}[Normal] Sidebar");

        assert_eq!(
            json["layout_mode"].as_str(),
            Some("Full"),
            "page {page} should render in Full layout at {PAGE_SIZE}"
        );
        assert_eq!(
            json["frames_rendered"].as_u64(),
            Some(10),
            "page {page} should render 10 headless frames"
        );
        assert_eq!(
            json["last_dirty_cells"].as_u64(),
            Some(41),
            "page {page} should report 41 dirty cells"
        );
        assert_eq!(
            sentinels["section"].as_str(),
            Some(page.as_str()),
            "page {page} sentinel section should match requested page"
        );
        assert_eq!(
            sentinels["top_bar"].as_str(),
            Some(expected_top_bar.as_str()),
            "page {page} top bar should name the active section"
        );
        assert_eq!(
            sentinels["content_hash"].as_str().map(str::len),
            Some(16),
            "page {page} should emit a 64-bit hex content hash"
        );

        insta::assert_snapshot!(
            format!("page_{}", page.to_lowercase()),
            page_signature(json)
        );
    }
}
