//! Behavioral end-to-end tests for reusable retained widgets:
//! - `TabBarRenderable`
//! - `ProgressBarRenderable`
//! - `OptionLineRenderable`
//! - `SideRailRenderable`

use std::sync::mpsc;

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::input::{KeyCode, KeyEvent, KeyModifiers};
use cellblit::retained::{
    OptionLineKind, OptionLineOptions, OptionLineRenderable, ProgressBarColors, ProgressBarOptions,
    ProgressBarRenderable, ProgressBarRole, ProgressBarStyle, ProgressBarThresholds, Renderable,
    RenderableOptions, SideRailHit, SideRailItem, SideRailOptions, SideRailRenderable,
    TabBarAction, TabBarHit, TabBarItem, TabBarOptions, TabBarRenderable, create_headless_renderer,
};
use cellblit::terminal::{MouseButton, MouseEvent};

fn cell_char(buffer: &OptimizedBuffer, x: u32, y: u32) -> Option<char> {
    match buffer.get(x, y).map(|c| c.content) {
        Some(CellContent::Char(ch)) => Some(ch),
        _ => None,
    }
}

fn row_text(buffer: &OptimizedBuffer, y: u32) -> String {
    let mut out = String::new();
    for x in 0..buffer.width() {
        out.push(cell_char(buffer, x, y).unwrap_or(' '));
    }
    out
}

fn bounds(left: i32, top: i32, width: u32, height: u32) -> RenderableOptions {
    RenderableOptions {
        left,
        top,
        width: Some(width),
        height: Some(height),
        ..RenderableOptions::default()
    }
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::empty())
}

#[test]
fn tab_bar_grouped_overflow_and_click_hit_testing() {
    let (sel_tx, sel_rx) = mpsc::channel();
    let (act_tx, act_rx) = mpsc::channel();

    let items = vec![
        TabBarItem::new("usage", "Usage"),
        TabBarItem::new("limits", "Limits"),
        TabBarItem::new("plugin", "Plugin"),
        TabBarItem::new("layout", "Layout").with_section("Settings"),
        TabBarItem::new("colors", "Colors").with_section("Settings"),
        TabBarItem::new("providers", "Providers").with_section("Settings"),
    ];
    let opts = TabBarOptions::new(items)
        .with_renderable(bounds(0, 0, 88, 1))
        .with_title("Quota")
        .with_action(TabBarAction::new("esc"))
        .with_on_select(move |_, item| {
            let sent = sel_tx.send(item.id.clone());
            assert!(sent.is_ok(), "selection channel stayed open");
        })
        .with_on_action(move || {
            let sent = act_tx.send(());
            assert!(sent.is_ok(), "action channel stayed open");
        });

    let mut bar = TabBarRenderable::new(opts);
    let mut wide = OptimizedBuffer::new(88, 2);
    bar.render(&mut wide, 0.0);

    let line = row_text(&wide, 0);
    assert!(line.contains("Quota"), "missing title in: {line:?}");
    assert!(line.contains("Usage"), "missing Usage tab in: {line:?}");
    assert!(line.contains("Limits"), "missing Limits tab in: {line:?}");
    assert_eq!(
        line.matches("Settings:").count(),
        1,
        "section label should appear exactly once: {line:?}"
    );
    assert!(
        line.trim_end().ends_with("esc"),
        "action should align to right edge: {line:?}"
    );
    assert!(
        !line.contains('‹') && !line.contains('›'),
        "wide bar should not show overflow chevrons: {line:?}"
    );

    // Click Limits tab using its rendered column position.
    let limits_col = line.find("Limits").map(|idx| idx as u32);
    assert!(limits_col.is_some(), "Limits column not found in {line:?}");
    if let Some(col) = limits_col {
        assert_eq!(bar.hit_test(col, 0), Some(TabBarHit::Tab(1)));
        assert_eq!(bar.handle_click(col, 0), Some(TabBarHit::Tab(1)));
        assert_eq!(bar.selected_index(), 1);
        let events: Vec<String> = sel_rx.try_iter().collect();
        assert_eq!(
            events.as_slice(),
            &["limits".to_owned()],
            "on_select callback must fire on click"
        );
    }

    // Click right-aligned action slot.
    let esc_col = line.rfind("esc").map(|idx| idx as u32);
    assert!(esc_col.is_some(), "esc action not found in {line:?}");
    if let Some(col) = esc_col {
        assert_eq!(bar.hit_test(col, 0), Some(TabBarHit::Action));
        assert_eq!(bar.handle_click(col, 0), Some(TabBarHit::Action));
        assert_eq!(act_rx.try_iter().count(), 1);
    }

    // Negative controls: clicking off-row or out-of-bounds selection must not mutate state.
    assert_eq!(bar.hit_test(0, 1), None);
    assert!(!bar.set_selected(99));
    assert_eq!(bar.selected_index(), 1);

    // Narrow layout triggers overflow chevrons and scrolls with selection.
    bar.state.width = Some(34);
    bar.set_selected(0);
    let mut narrow = OptimizedBuffer::new(34, 1);
    bar.render(&mut narrow, 0.0);
    let narrow_start = row_text(&narrow, 0);
    assert!(
        narrow_start.contains('›'),
        "narrow bar at index 0 must show right overflow chevron: {narrow_start:?}"
    );
    assert!(
        narrow_start.trim_end().ends_with("esc"),
        "action must stay pinned on narrow overflow: {narrow_start:?}"
    );

    // Select last tab so bar scrolls right and displays left overflow chevron.
    assert!(bar.set_selected(5));
    let mut narrow_end = OptimizedBuffer::new(34, 1);
    bar.render(&mut narrow_end, 0.0);
    let narrow_end_line = row_text(&narrow_end, 0);
    assert!(
        narrow_end_line.contains('‹'),
        "scrolled narrow bar must show left overflow chevron: {narrow_end_line:?}"
    );
    assert!(
        narrow_end_line.contains("Providers"),
        "selected tab must scroll into view: {narrow_end_line:?}"
    );

    // Verify retained CliRenderer mouse dispatch integrates cleanly.
    let mut renderer = create_headless_renderer(60, 4);
    let (click_tx, click_rx) = mpsc::channel();
    let retained_bar = TabBarRenderable::new(
        TabBarOptions::new(vec![
            TabBarItem::new("a", "Alpha"),
            TabBarItem::new("b", "Beta"),
        ])
        .with_renderable(bounds(0, 0, 40, 1))
        .with_on_select(move |idx, _| {
            let sent = click_tx.send(idx);
            assert!(sent.is_ok(), "click channel stayed open");
        }),
    );
    renderer.root().add(Box::new(retained_bar));
    let row0 = row_text(renderer.render_frame_headless(), 0);
    if let Some(beta_col) = row0.find("Beta") {
        let ev = MouseEvent::press(beta_col as u32, 0, MouseButton::Left);
        renderer.dispatch_mouse(&ev);
    }
    assert_eq!(
        click_rx.try_recv().ok(),
        Some(1),
        "CliRenderer mouse dispatch should select clicked tab"
    );
}

#[test]
fn progress_bar_pace_marker_and_threshold_roles() {
    let colors = ProgressBarColors {
        plenty: Rgba::from_rgb_hex(0x00CC66),
        warning: Rgba::from_rgb_hex(0xEEAA22),
        critical: Rgba::from_rgb_hex(0xEE3355),
        track: Rgba::from_rgb_hex(0x333844),
        pace_marker: Rgba::from_rgb_hex(0xFFFFFF),
        background: Rgba::from_rgb_hex(0x101218),
    };

    // Normal (% used) thresholds: plenty -> warning -> critical.
    let mut bar = ProgressBarRenderable::new(
        ProgressBarOptions::new(0.30)
            .with_renderable(bounds(0, 0, 20, 1))
            .with_pace_fraction(Some(0.50))
            .with_style(ProgressBarStyle::Solid)
            .with_thresholds(ProgressBarThresholds::new(0.70, 0.90))
            .with_colors(colors),
    );
    assert_eq!(bar.role(), ProgressBarRole::Plenty);
    assert_eq!(bar.fill_color(), colors.plenty);

    let mut buf = OptimizedBuffer::new(20, 2);
    bar.render(&mut buf, 0.0);
    let row0 = row_text(&buf, 0);
    assert!(
        row0.contains('█'),
        "solid bar must draw filled blocks: {row0:?}"
    );
    assert!(
        row0.contains('░'),
        "solid bar must draw track blocks: {row0:?}"
    );
    assert!(row0.contains('┃'), "pace marker must appear: {row0:?}");
    let pace_col = bar.pace_column(20);
    assert_eq!(pace_col, Some(10));
    assert_eq!(
        buf.get(0, 0).map(|c| c.fg),
        Some(colors.plenty),
        "filled cell must use plenty role color"
    );
    assert_eq!(
        cell_char(&buf, 10, 0),
        Some('┃'),
        "pace marker must sit at pace_column"
    );
    assert_eq!(
        buf.get(10, 0).map(|c| c.fg),
        Some(colors.pace_marker),
        "pace marker must use pace_marker color"
    );

    bar.set_fraction(0.75);
    assert_eq!(bar.role(), ProgressBarRole::Warning);
    assert_eq!(bar.fill_color(), colors.warning);

    bar.set_fraction(0.95);
    assert_eq!(bar.role(), ProgressBarRole::Critical);
    assert_eq!(bar.fill_color(), colors.critical);

    // Inverted (% remaining) mode with Thin style and no pace marker.
    let remaining_bar = ProgressBarRenderable::new(
        ProgressBarOptions::new(0.15)
            .with_style(ProgressBarStyle::Thin)
            .with_pace_fraction(None)
            .with_thresholds(ProgressBarThresholds::new(0.30, 0.10))
            .with_invert_thresholds(true)
            .with_colors(colors),
    );
    assert_eq!(remaining_bar.role(), ProgressBarRole::Warning);
    let mut thin_buf = OptimizedBuffer::new(10, 1);
    remaining_bar.render_at(&mut thin_buf, 0, 0, 10);
    let thin_row = row_text(&thin_buf, 0);
    assert!(thin_row.contains('━'), "thin bar must draw ━: {thin_row:?}");
    assert!(thin_row.contains('─'), "thin bar must draw ─: {thin_row:?}");
    assert!(
        !thin_row.contains('┃'),
        "negative control: pace_fraction=None must draw no pace marker: {thin_row:?}"
    );

    // Negative controls: NaN, negative, >1.0 clamping and zero width.
    bar.set_fraction(f64::NAN);
    assert_eq!(bar.fraction(), 0.0);
    bar.set_fraction(-2.5);
    assert_eq!(bar.fraction(), 0.0);
    bar.set_fraction(3.5);
    assert_eq!(bar.fraction(), 1.0);
    let mut untouched = OptimizedBuffer::new(4, 1);
    bar.render_at(&mut untouched, 0, 0, 0);
    assert_eq!(row_text(&untouched, 0), "    ");
}

#[test]
fn option_line_toggle_stepper_keyboard_and_mouse() {
    let (change_tx, change_rx) = mpsc::channel();

    let mut toggle = OptionLineRenderable::new(
        OptionLineOptions::new("Show sidebar", OptionLineKind::toggle(true))
            .with_renderable(bounds(0, 0, 36, 1))
            .with_selected(true)
            .with_label_width(18)
            .with_on_change(move |kind| {
                let entry = match kind {
                    OptionLineKind::Toggle { value, .. } => format!("toggle:{value}"),
                    OptionLineKind::Stepper { options, index } => {
                        options.get(*index).cloned().unwrap_or_default()
                    }
                };
                let sent = change_tx.send(entry);
                assert!(sent.is_ok(), "change channel stayed open");
            }),
    );

    let mut buf = OptimizedBuffer::new(36, 2);
    toggle.render(&mut buf, 0.0);
    let selected_row = row_text(&buf, 0);
    assert!(
        selected_row.contains("Show sidebar"),
        "missing label: {selected_row:?}"
    );
    assert!(
        selected_row.contains("‹ on ›"),
        "missing toggle indicator: {selected_row:?}"
    );
    let selected_bg = buf.get(0, 0).map(|c| c.bg);

    // Toggle via Space and Enter.
    assert!(toggle.handle_key_press(&key(KeyCode::Char(' '))));
    assert_eq!(toggle.toggle_value(), Some(false));
    assert_eq!(toggle.value_text(), "off");
    assert!(toggle.handle_key_press(&key(KeyCode::Enter)));
    assert_eq!(toggle.toggle_value(), Some(true));
    let changes: Vec<String> = change_rx.try_iter().collect();
    assert_eq!(
        changes.as_slice(),
        &["toggle:false".to_owned(), "toggle:true".to_owned()]
    );

    // Unselected row uses distinct background color.
    toggle.set_selected(false);
    let mut buf_unselected = OptimizedBuffer::new(36, 1);
    toggle.render(&mut buf_unselected, 0.0);
    assert_ne!(
        buf_unselected.get(0, 0).map(|c| c.bg),
        selected_bg,
        "selected row must have distinct highlight background"
    );

    // Stepper wrapping with Right / Left / Space.
    let mut stepper = OptionLineRenderable::new(
        OptionLineOptions::new(
            "Density",
            OptionLineKind::stepper(
                vec![
                    "compact".to_owned(),
                    "balanced".to_owned(),
                    "detailed".to_owned(),
                ],
                0,
            ),
        )
        .with_renderable(bounds(0, 0, 36, 1)),
    );
    assert_eq!(stepper.value_text(), "compact");
    assert!(stepper.handle_key_press(&key(KeyCode::Right)));
    assert_eq!(stepper.stepper_index(), Some(1));
    assert_eq!(stepper.value_text(), "balanced");
    assert!(stepper.handle_key_press(&key(KeyCode::Char(' '))));
    assert_eq!(stepper.stepper_index(), Some(2));
    assert!(stepper.handle_key_press(&key(KeyCode::Right)));
    assert_eq!(stepper.stepper_index(), Some(0));
    assert!(stepper.handle_key_press(&key(KeyCode::Left)));
    assert_eq!(stepper.stepper_index(), Some(2));

    // Negative controls: unrelated key returns false without mutating; empty stepper is safe.
    assert!(!stepper.handle_key_press(&key(KeyCode::Char('z'))));
    assert_eq!(stepper.stepper_index(), Some(2));

    let mut empty_stepper = OptionLineRenderable::new(OptionLineOptions::new(
        "Empty",
        OptionLineKind::stepper(Vec::new(), 0),
    ));
    assert!(!empty_stepper.step_next());
    assert!(!empty_stepper.step_prev());
    assert_eq!(empty_stepper.stepper_index(), None);
}

#[test]
fn side_rail_navigation_mouse_click_and_scrollable_body() {
    let (picked_tx, picked_rx) = mpsc::channel();

    let mut rail = SideRailRenderable::new(
        SideRailOptions::new(vec![
            SideRailItem::new("today", "Today").with_badge("3"),
            SideRailItem::new("week", "7 Days").with_badge("12"),
            SideRailItem::new("month", "30 Days"),
        ])
        .with_renderable(bounds(2, 1, 50, 6))
        .with_rail_width(14)
        .with_content_lines(20)
        .with_on_select(move |_, item| {
            let sent = picked_tx.send(item.id.clone());
            assert!(sent.is_ok(), "picked channel stayed open");
        }),
    );

    // Body starts right of the 14-col rail + 1-col divider.
    assert_eq!(rail.body_rect(), (17, 1, 35, 6));
    assert_eq!(rail.max_scroll_offset(), 14);

    let mut buf = OptimizedBuffer::new(56, 8);
    rail.render(&mut buf, 0.0);
    let row1 = row_text(&buf, 1);
    let row2 = row_text(&buf, 2);
    assert!(row1.contains("Today"), "missing first rail item: {row1:?}");
    assert!(row1.contains('3'), "missing rail badge: {row1:?}");
    assert!(row1.contains('│'), "missing divider glyph: {row1:?}");
    assert!(
        row2.contains("7 Days"),
        "missing second rail item: {row2:?}"
    );

    // Keyboard navigation moves selection and scrolls body.
    assert!(!rail.move_up(), "negative control: cannot move above 0");
    assert!(rail.handle_key_press(&key(KeyCode::Down)));
    assert_eq!(rail.selected_index(), 1);
    assert!(rail.handle_key_press(&key(KeyCode::Down)));
    assert_eq!(rail.selected_index(), 2);
    assert!(!rail.move_down(), "negative control: cannot move past end");
    let picked: Vec<String> = picked_rx.try_iter().collect();
    assert_eq!(picked.as_slice(), &["week".to_owned(), "month".to_owned()]);

    assert!(rail.handle_key_press(&key(KeyCode::PageDown)));
    assert!(rail.scroll_offset() > 0);
    assert_eq!(rail.scroll_body_by(100), 14, "scroll must clamp at max");
    assert_eq!(rail.scroll_body_by(-100), 0, "scroll must clamp at 0");

    // Click rail item 0 and click body pane.
    assert_eq!(rail.hit_test(3, 1), Some(SideRailHit::Item(0)));
    assert_eq!(rail.handle_click(3, 1), Some(SideRailHit::Item(0)));
    assert_eq!(rail.selected_index(), 0);
    assert_eq!(rail.hit_test(20, 2), Some(SideRailHit::Body));
    assert_eq!(rail.handle_click(20, 2), Some(SideRailHit::Body));
    assert_eq!(rail.selected_index(), 0);

    // Negative controls: click below last item or outside container returns None.
    assert_eq!(rail.hit_test(3, 5), None);
    assert_eq!(rail.hit_test(0, 0), None);
}
