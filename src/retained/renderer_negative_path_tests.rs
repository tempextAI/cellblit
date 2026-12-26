use super::*;

#[test]
fn destroyed_renderer_refuses_scrollback_readiness() {
    let mut passthrough = CliRenderer::new(40, 10);
    assert!(matches!(
        passthrough.capture_stdout_to_scrollback_checked("hello\n"),
        Err(ScrollbackError::NotCapturingStdout)
    ));
    assert!(matches!(
        passthrough.capture_stdout_bytes_to_scrollback(b"hello\n"),
        Err(ScrollbackError::NotCapturingStdout)
    ));

    let mut renderer = CliRenderer::new(40, 10);
    renderer.destroy();
    assert!(matches!(
        renderer.check_scrollback_ready(),
        Err(ScrollbackError::Destroyed)
    ));
    assert!(matches!(
        renderer.capture_stdout_to_scrollback_checked("hello\n"),
        Err(ScrollbackError::Destroyed)
    ));
    assert!(matches!(
        renderer.capture_stdout_bytes_to_scrollback(b"hello\n"),
        Err(ScrollbackError::Destroyed)
    ));

    assert!(matches!(
        AnimationClock::validate_options(0.0, AnimationTickOptions::default()),
        Err(AnimationTickError::InvalidFps(_))
    ));
    assert!(matches!(
        AnimationClock::validate_options(
            60.0,
            AnimationTickOptions {
                tolerance_ms: Some(100.0),
            },
        ),
        Err(AnimationTickError::InvalidTolerance { .. })
    ));
    assert!(AnimationClock::validate_options(60.0, AnimationTickOptions::default()).is_ok());
}
