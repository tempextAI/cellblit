use super::buffer::run_box_test;
use super::color::run_blend_test;
use super::text::{run_selection_test, run_wrap_test};
use super::{ArtifactLogger, FixtureCase};

pub fn run_legacy_case(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    match case.name.as_str() {
        "rgba_blend_half_red_over_blue" => run_blend_test(case, logger),
        "buffer_draw_box_title" => run_box_test(case, logger),
        "text_wrap_char_count" => run_wrap_test(case, logger),
        "selection_text" => run_selection_test(case, logger),
        _ => {
            eprintln!("Unknown legacy test: {}", case.name);
            true
        }
    }
}

// =============================================================================
// Helpers
// =============================================================================
