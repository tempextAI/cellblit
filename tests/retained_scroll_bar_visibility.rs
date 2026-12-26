//! Behaviour tests for `ScrollBarRenderable` visibility and the arrow flag
//!. Expected values are traced from upstream
//! `ScrollBar.ts` (:38-50, :92-101, :162-176, :260-265).

use std::error::Error;

use cellblit::retained::{
    ArrowDirection, Renderable, RenderableOptions, ScrollBarOptions, ScrollBarRenderable,
    SliderOrientation,
};

type TestResult = Result<(), Box<dyn Error>>;

/// A bar at (0, 0), width 1, height 10, running `orientation`. Fails when the
/// new bar is not visible: upstream's constructor never recalculates the
/// visibility, so a new bar keeps the `visible` option (default `true`).
fn new_bar(orientation: SliderOrientation) -> Result<ScrollBarRenderable, Box<dyn Error>> {
    let renderable = RenderableOptions {
        left: 0,
        top: 0,
        width: Some(1),
        height: Some(10),
        ..RenderableOptions::default()
    };
    let bar =
        ScrollBarRenderable::new(ScrollBarOptions::new(orientation).with_renderable(renderable));
    if !bar.visible() {
        return Err("a new bar is hidden".into());
    }
    Ok(bar)
}

#[test]
fn a_new_bar_is_visible_with_hidden_arrows() -> TestResult {
    let vertical = new_bar(SliderOrientation::Vertical)?;
    assert!(vertical.visible());
    assert!(!vertical.show_arrows());
    assert!(!vertical.start_arrow().visible());
    assert!(!vertical.end_arrow().visible());
    assert_eq!(vertical.start_arrow().direction(), ArrowDirection::Up);
    assert_eq!(vertical.end_arrow().direction(), ArrowDirection::Down);

    let horizontal = new_bar(SliderOrientation::Horizontal)?;
    assert!(horizontal.visible());
    assert_eq!(horizontal.start_arrow().direction(), ArrowDirection::Left);
    assert_eq!(horizontal.end_arrow().direction(), ArrowDirection::Right);
    Ok(())
}

#[test]
fn size_setters_hide_a_bar_whose_content_fits() -> TestResult {
    let mut bar = new_bar(SliderOrientation::Vertical)?;
    bar.set_scroll_size(10.0);
    assert!(bar.visible(), "scroll 10 over viewport 0 has ratio 0");
    bar.state.dirty = false;
    bar.set_viewport_size(10.0);
    assert!(!bar.visible(), "scroll 10 over viewport 10 has ratio 1");
    assert!(bar.is_dirty());
    // The hide came from the size rule, not from manual control, so a later
    // size change recalculates again.
    bar.set_scroll_size(20.0);
    assert!(bar.visible(), "scroll 20 over viewport 10 has ratio 0.5");
    Ok(())
}

#[test]
fn set_visible_takes_manual_control() -> TestResult {
    let mut bar = new_bar(SliderOrientation::Vertical)?;
    bar.set_scroll_size(10.0);
    bar.set_viewport_size(10.0);
    assert!(!bar.visible());
    bar.set_visible(true);
    assert!(bar.visible());
    bar.set_scroll_size(5.0);
    assert!(bar.visible(), "manual control keeps the bar visible");
    bar.set_viewport_size(20.0);
    assert!(bar.visible(), "manual control keeps the bar visible");
    Ok(())
}

#[test]
fn reset_visibility_control_recalculates() -> TestResult {
    let mut bar = new_bar(SliderOrientation::Vertical)?;
    bar.set_scroll_size(10.0);
    bar.set_viewport_size(10.0);
    bar.set_visible(true);
    bar.set_scroll_size(5.0);
    assert!(bar.visible());
    bar.state.dirty = false;
    bar.reset_visibility_control();
    assert!(!bar.visible(), "scroll 5 over viewport 10 has ratio 1");
    assert!(bar.is_dirty());
    bar.set_scroll_size(40.0);
    assert!(bar.visible(), "size rule applies again after the reset");
    Ok(())
}

#[test]
fn show_arrows_sets_both_arrows_visible() -> TestResult {
    let mut bar = new_bar(SliderOrientation::Vertical)?;
    bar.set_show_arrows(true);
    assert!(bar.show_arrows());
    assert!(bar.start_arrow().visible());
    assert!(bar.end_arrow().visible());
    bar.set_show_arrows(false);
    assert!(!bar.show_arrows());
    assert!(!bar.start_arrow().visible());
    assert!(!bar.end_arrow().visible());

    let shown = ScrollBarRenderable::new(
        ScrollBarOptions::new(SliderOrientation::Horizontal).with_show_arrows(true),
    );
    assert!(shown.show_arrows());
    assert!(shown.start_arrow().visible());
    assert!(shown.end_arrow().visible());
    Ok(())
}
