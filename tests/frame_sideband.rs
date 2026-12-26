use cellblit::renderer::{FrameSideband, ThreadedRenderer};
use cellblit::{Cell, Renderer, Style};
use std::io;
use std::process::Command;

const CHILD_ENV: &str = "OPENTUI_FRAME_SIDEBAND_CHILD";
const BEFORE: &[u8] = b"__FRAME_SIDEBAND_BEFORE__";
const AFTER: &[u8] = b"__FRAME_SIDEBAND_AFTER__";

fn find_bytes(haystack: &[u8], needle: &[u8]) -> io::Result<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
        .ok_or_else(|| io::Error::other(format!("missing output marker: {needle:?}")))
}

#[test]
fn frame_sideband_api_is_public() {
    let sideband = FrameSideband::new(vec![1], vec![2]);
    assert_eq!(sideband.byte_len(), 2);

    let _: fn(&mut Renderer, FrameSideband) -> std::io::Result<()> =
        Renderer::present_with_sideband;
    let _: fn(&mut ThreadedRenderer, FrameSideband) -> std::io::Result<()> =
        ThreadedRenderer::present_with_sideband;
}

#[test]
fn direct_renderer_public_methods_write_ordered_output() -> io::Result<()> {
    let output = Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "direct_renderer_output_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_ENV, "1")
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "child renderer test failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )));
    }

    let legacy_cell = find_bytes(&output.stdout, b"^")?;
    let before = find_bytes(&output.stdout, BEFORE)?;
    let sideband_cell = find_bytes(&output.stdout, b"~")?;
    let after = find_bytes(&output.stdout, AFTER)?;
    assert!(legacy_cell < before);
    assert!(before < sideband_cell);
    assert!(sideband_cell < after);
    Ok(())
}

#[test]
fn direct_renderer_output_child() -> io::Result<()> {
    if std::env::var_os(CHILD_ENV).is_none() {
        eprintln!("GATE-SKIP:direct_renderer_output_child:{CHILD_ENV} unset");
        return Ok(());
    }

    let options = cellblit::renderer::RendererOptions {
        use_alt_screen: false,
        hide_cursor: false,
        enable_mouse: false,
        query_capabilities: false,
    };
    let mut renderer = Renderer::new_with_options(10, 1, options)?;
    renderer.capabilities_mut().sync_output = false;
    renderer.clear();
    renderer.buffer().set(0, 0, Cell::new('^', Style::NONE));
    renderer.present()?;
    renderer.clear();
    renderer.buffer().set(0, 0, Cell::new('~', Style::NONE));
    renderer.present_with_sideband(FrameSideband::new(BEFORE.to_vec(), AFTER.to_vec()))?;
    Ok(())
}
