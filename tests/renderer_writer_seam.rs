//! End-to-end tests for the renderer `io::Write` writer seam.
//!
//! Verifies that `Renderer` and `ThreadedRenderer` built with a caller-supplied
//! `Box<dyn Write + Send>` send every startup, `present`, `present_with_sideband`,
//! and teardown byte to that writer, write zero bytes to stdout, and emit bytes
//! identical to the stdout path for the same frames.

use cellblit::color::Rgba;
use cellblit::renderer::{FrameSideband, Renderer, RendererOptions, ThreadedRenderer};
use cellblit::style::Style;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};

const BEFORE_SIDEBAND: &[u8] = b"\x1b]99;so5isb-before\x1b\\";
const AFTER_SIDEBAND: &[u8] = b"\x1b]99;so5isb-after\x1b\\";

#[derive(Clone, Default)]
struct SharedBuffer {
    bytes: Arc<Mutex<Vec<u8>>>,
}

impl SharedBuffer {
    fn snapshot(&self) -> Vec<u8> {
        self.bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl Write for SharedBuffer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn managed_options() -> RendererOptions {
    RendererOptions {
        use_alt_screen: true,
        hide_cursor: true,
        enable_mouse: true,
        query_capabilities: false,
    }
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn unmanaged_and_split_footer_writer_seam_route_bytes_to_caller_writer() -> io::Result<()> {
    let direct_sink = SharedBuffer::default();
    let mut direct = Renderer::new_unmanaged_with_writer(24, 4, Box::new(direct_sink.clone()))?;
    assert!(
        direct_sink.snapshot().is_empty(),
        "unmanaged writer renderer must write zero startup bytes"
    );
    direct.set_synchronized_output(Some(true));
    direct
        .buffer()
        .draw_text(0, 0, "Direct unmanaged", Style::fg(Rgba::WHITE));
    direct.present()?;
    direct
        .buffer()
        .draw_text(0, 1, "Direct sideband", Style::fg(Rgba::GREEN));
    direct.present_with_sideband(FrameSideband::new(
        BEFORE_SIDEBAND.to_vec(),
        AFTER_SIDEBAND.to_vec(),
    ))?;
    let before_drop_len = direct_sink.snapshot().len();
    drop(direct);
    let direct_bytes = direct_sink.snapshot();
    assert_eq!(
        direct_bytes.len(),
        before_drop_len,
        "unmanaged writer renderer must write zero restore bytes on drop"
    );
    assert!(contains_subslice(&direct_bytes, b"Direct unmanaged"));
    assert!(contains_subslice(&direct_bytes, b"Direct sideband"));
    assert!(contains_subslice(&direct_bytes, BEFORE_SIDEBAND));
    assert!(contains_subslice(&direct_bytes, AFTER_SIDEBAND));

    let threaded_sink = SharedBuffer::default();
    let mut threaded =
        ThreadedRenderer::new_unmanaged_with_writer(24, 4, Box::new(threaded_sink.clone()))?;
    assert!(
        threaded_sink.snapshot().is_empty(),
        "unmanaged threaded writer renderer must write zero startup bytes"
    );
    threaded
        .buffer()
        .draw_text(0, 0, "Threaded unmanaged", Style::fg(Rgba::WHITE));
    threaded.present()?;
    threaded
        .buffer()
        .draw_text(0, 1, "Threaded sideband", Style::fg(Rgba::GREEN));
    threaded.present_with_sideband(FrameSideband::new(
        BEFORE_SIDEBAND.to_vec(),
        AFTER_SIDEBAND.to_vec(),
    ))?;
    let before_shutdown_len = threaded_sink.snapshot().len();
    threaded.shutdown()?;
    let threaded_bytes = threaded_sink.snapshot();
    assert_eq!(
        threaded_bytes.len(),
        before_shutdown_len,
        "unmanaged threaded writer renderer must write zero restore bytes on shutdown"
    );
    assert!(contains_subslice(&threaded_bytes, b"Threaded unmanaged"));
    assert!(contains_subslice(&threaded_bytes, b"Threaded sideband"));
    assert!(contains_subslice(&threaded_bytes, BEFORE_SIDEBAND));
    assert!(contains_subslice(&threaded_bytes, AFTER_SIDEBAND));

    let err = Renderer::new_split_footer_with_writer(
        24,
        8,
        0,
        managed_options(),
        Box::new(SharedBuffer::default()),
    )
    .err()
    .ok_or_else(|| io::Error::other("footer_height 0 must fail"))?;
    assert_eq!(err.kind(), io::ErrorKind::InvalidInput);

    let split_sink = SharedBuffer::default();
    let mut split = Renderer::new_split_footer_with_writer(
        24,
        8,
        3,
        managed_options(),
        Box::new(split_sink.clone()),
    )?;
    split
        .buffer()
        .draw_text(0, 0, "Footer row", Style::fg(Rgba::WHITE));
    split.present()?;
    split.cleanup()?;
    let split_bytes = split_sink.snapshot();
    assert!(contains_subslice(&split_bytes, b"Footer row"));
    Ok(())
}

#[cfg(unix)]
mod unix_socket_e2e {
    use super::{
        AFTER_SIDEBAND, BEFORE_SIDEBAND, Renderer, ThreadedRenderer, contains_subslice,
        managed_options,
    };
    use cellblit::color::Rgba;
    use cellblit::renderer::FrameSideband;
    use cellblit::style::Style;
    use cellblit::terminal::OutputCapture;
    use std::fs;
    use std::io::{self, Read};
    use std::os::unix::net::UnixStream;
    use std::path::Path;
    use std::process::Command;
    use std::thread;

    const CHILD_MODE_ENV: &str = "OPENTUI_WRITER_SEAM_MODE";
    const STDOUT_FILE_ENV: &str = "OPENTUI_WRITER_SEAM_STDOUT_FILE";
    const SOCKET_FILE_ENV: &str = "OPENTUI_WRITER_SEAM_SOCKET_FILE";

    fn drive_direct(renderer: &mut Renderer) -> io::Result<()> {
        renderer.set_synchronized_output(Some(true));
        renderer
            .buffer()
            .draw_text(0, 0, "Hello socket", Style::fg(Rgba::WHITE));
        renderer.present()?;
        renderer
            .buffer()
            .draw_text(0, 1, "Sideband row", Style::fg(Rgba::GREEN));
        renderer.present_with_sideband(FrameSideband::new(
            BEFORE_SIDEBAND.to_vec(),
            AFTER_SIDEBAND.to_vec(),
        ))?;
        renderer.cleanup()
    }

    fn drive_threaded(mut renderer: ThreadedRenderer) -> io::Result<()> {
        renderer.set_synchronized_output(Some(true))?;
        renderer
            .buffer()
            .draw_text(0, 0, "Hello socket", Style::fg(Rgba::WHITE));
        renderer.present()?;
        renderer
            .buffer()
            .draw_text(0, 1, "Sideband row", Style::fg(Rgba::GREEN));
        renderer.present_with_sideband(FrameSideband::new(
            BEFORE_SIDEBAND.to_vec(),
            AFTER_SIDEBAND.to_vec(),
        ))?;
        renderer.shutdown()
    }

    fn drain_socket(mut reader: UnixStream) -> thread::JoinHandle<io::Result<Vec<u8>>> {
        thread::spawn(move || {
            let mut buf = Vec::new();
            reader.read_to_end(&mut buf)?;
            Ok(buf)
        })
    }

    fn run_child(mode: &str) -> io::Result<(Vec<u8>, Vec<u8>)> {
        let dir = tempfile::tempdir()?;
        let stdout_path = dir.path().join("stdout.bin");
        let socket_path = dir.path().join("socket.bin");
        let exe = std::env::current_exe()?;
        let output = Command::new(exe)
            .args([
                "--exact",
                "unix_socket_e2e::writer_seam_child",
                "--nocapture",
                "--test-threads=1",
            ])
            .env_clear()
            .env("TERM", "xterm-256color")
            .env("COLORTERM", "truecolor")
            .env("LANG", "en_US.UTF-8")
            .env(CHILD_MODE_ENV, mode)
            .env(STDOUT_FILE_ENV, &stdout_path)
            .env(SOCKET_FILE_ENV, &socket_path)
            .output()?;
        if !output.status.success() {
            return Err(io::Error::other(format!(
                "child mode {mode} failed: {}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            )));
        }
        let stdout_bytes = fs::read(&stdout_path)?;
        let socket_bytes = fs::read(&socket_path)?;
        Ok((stdout_bytes, socket_bytes))
    }

    fn write_outputs(
        stdout_path: &Path,
        socket_path: &Path,
        stdout_bytes: &[u8],
        socket_bytes: &[u8],
    ) -> io::Result<()> {
        fs::write(stdout_path, stdout_bytes)?;
        fs::write(socket_path, socket_bytes)
    }

    #[test]
    fn writer_seam_child() -> io::Result<()> {
        let Ok(mode) = std::env::var(CHILD_MODE_ENV) else {
            eprintln!("GATE-SKIP:writer_seam_child:{CHILD_MODE_ENV} unset");
            return Ok(());
        };
        let stdout_path = std::env::var_os(STDOUT_FILE_ENV)
            .ok_or_else(|| io::Error::other("missing stdout file env"))?;
        let socket_path = std::env::var_os(SOCKET_FILE_ENV)
            .ok_or_else(|| io::Error::other("missing socket file env"))?;

        let (reader_sock, writer_sock) = UnixStream::pair()?;
        let reader_handle = drain_socket(reader_sock);

        let capture = OutputCapture::stdout()?;
        let run_result = match mode.as_str() {
            "direct_socket" => {
                let mut renderer =
                    Renderer::new_with_writer(24, 4, managed_options(), Box::new(writer_sock))?;
                let res = drive_direct(&mut renderer);
                drop(renderer);
                res
            }
            "direct_stdout" => {
                drop(writer_sock);
                let mut renderer = Renderer::new_with_options(24, 4, managed_options())?;
                let res = drive_direct(&mut renderer);
                drop(renderer);
                res
            }
            "threaded_socket" => {
                let renderer = ThreadedRenderer::new_with_writer(
                    24,
                    4,
                    managed_options(),
                    Box::new(writer_sock),
                )?;
                drive_threaded(renderer)
            }
            "threaded_stdout" => {
                drop(writer_sock);
                let renderer = ThreadedRenderer::new_with_options(24, 4, managed_options())?;
                drive_threaded(renderer)
            }
            "direct_drop_only" => {
                let mut renderer =
                    Renderer::new_with_writer(24, 4, managed_options(), Box::new(writer_sock))?;
                renderer
                    .buffer()
                    .draw_text(0, 0, "Drop teardown", Style::fg(Rgba::WHITE));
                renderer.present()?;
                // Drop without calling cleanup() explicitly.
                drop(renderer);
                Ok(())
            }
            "threaded_drop_only" => {
                let mut renderer = ThreadedRenderer::new_with_writer(
                    24,
                    4,
                    managed_options(),
                    Box::new(writer_sock),
                )?;
                renderer
                    .buffer()
                    .draw_text(0, 0, "Threaded drop", Style::fg(Rgba::WHITE));
                renderer.present()?;
                // Drop without calling shutdown() explicitly.
                drop(renderer);
                Ok(())
            }
            "query_and_pixel_probe" => {
                let mut opts = managed_options();
                opts.query_capabilities = true;
                let mut renderer = Renderer::new_with_writer(24, 4, opts, Box::new(writer_sock))?;
                let _ = renderer.query_cell_pixel_size()?;
                renderer.cleanup()?;
                drop(renderer);
                Ok(())
            }
            "split_and_unmanaged_isolation" => {
                let mut unmanaged =
                    Renderer::new_unmanaged_with_writer(24, 4, Box::new(writer_sock.try_clone()?))?;
                unmanaged
                    .buffer()
                    .draw_text(0, 0, "Iso unmanaged", Style::fg(Rgba::WHITE));
                unmanaged.present()?;
                drop(unmanaged);

                let mut split = Renderer::new_split_footer_with_writer(
                    24,
                    8,
                    3,
                    managed_options(),
                    Box::new(writer_sock),
                )?;
                split
                    .buffer()
                    .draw_text(0, 0, "Iso footer", Style::fg(Rgba::WHITE));
                split.present()?;
                split.cleanup()?;
                drop(split);
                Ok(())
            }
            other => Err(io::Error::other(format!("unknown child mode: {other}"))),
        };
        let captured_stdout = capture.restore()?;
        let captured_socket = reader_handle
            .join()
            .map_err(|_| io::Error::other("socket reader thread panicked"))??;
        run_result?;
        write_outputs(
            Path::new(&stdout_path),
            Path::new(&socket_path),
            &captured_stdout,
            &captured_socket,
        )
    }

    #[test]
    fn renderer_sends_all_bytes_to_unix_socket_and_none_to_stdout_matching_stdout_path()
    -> io::Result<()> {
        // Negative control: stdout path writes frames/sideband/teardown to stdout
        // and sends zero bytes to the unused socket.
        let (direct_stdout_bytes, direct_unused_socket) = run_child("direct_stdout")?;
        assert!(
            !direct_stdout_bytes.is_empty(),
            "negative control: stdout Renderer must emit bytes to stdout"
        );
        assert!(
            direct_unused_socket.is_empty(),
            "negative control: stdout Renderer must not write to socket"
        );

        let (direct_seam_stdout, direct_socket_bytes) = run_child("direct_socket")?;
        assert!(
            direct_seam_stdout.is_empty(),
            "Renderer::new_with_writer must write zero bytes to stdout, got {} bytes",
            direct_seam_stdout.len()
        );
        assert!(contains_subslice(&direct_socket_bytes, b"\x1b[?1049h"));
        assert!(contains_subslice(&direct_socket_bytes, b"\x1b[?25l"));
        assert!(contains_subslice(&direct_socket_bytes, b"Hello socket"));
        assert!(contains_subslice(&direct_socket_bytes, b"Sideband row"));
        assert!(contains_subslice(&direct_socket_bytes, BEFORE_SIDEBAND));
        assert!(contains_subslice(&direct_socket_bytes, AFTER_SIDEBAND));
        assert!(contains_subslice(&direct_socket_bytes, b"\x1b[?1049l"));
        assert!(contains_subslice(&direct_socket_bytes, b"\x1b[?25h"));
        assert_eq!(
            direct_socket_bytes, direct_stdout_bytes,
            "Renderer socket bytes must match stdout path byte-for-byte"
        );
        Ok(())
    }

    #[test]
    fn threaded_renderer_sends_all_bytes_to_unix_socket_and_none_to_stdout_matching_stdout_path()
    -> io::Result<()> {
        let (threaded_stdout_bytes, threaded_unused_socket) = run_child("threaded_stdout")?;
        assert!(
            !threaded_stdout_bytes.is_empty(),
            "negative control: stdout ThreadedRenderer must emit bytes to stdout"
        );
        assert!(
            threaded_unused_socket.is_empty(),
            "negative control: stdout ThreadedRenderer must not write to socket"
        );

        let (threaded_seam_stdout, threaded_socket_bytes) = run_child("threaded_socket")?;
        assert!(
            threaded_seam_stdout.is_empty(),
            "ThreadedRenderer::new_with_writer must write zero bytes to stdout, got {} bytes",
            threaded_seam_stdout.len()
        );
        assert!(contains_subslice(&threaded_socket_bytes, b"\x1b[?1049h"));
        assert!(contains_subslice(&threaded_socket_bytes, b"\x1b[?25l"));
        assert!(contains_subslice(&threaded_socket_bytes, b"Hello socket"));
        assert!(contains_subslice(&threaded_socket_bytes, b"Sideband row"));
        assert!(contains_subslice(&threaded_socket_bytes, BEFORE_SIDEBAND));
        assert!(contains_subslice(&threaded_socket_bytes, AFTER_SIDEBAND));
        assert!(contains_subslice(&threaded_socket_bytes, b"\x1b[?1049l"));
        assert!(contains_subslice(&threaded_socket_bytes, b"\x1b[?25h"));
        assert_eq!(
            threaded_socket_bytes, threaded_stdout_bytes,
            "ThreadedRenderer socket bytes must match stdout path byte-for-byte"
        );
        Ok(())
    }

    #[test]
    fn drop_teardown_probes_split_footer_and_broken_pipe_stay_isolated_from_stdout()
    -> io::Result<()> {
        for (mode, expected_text) in [
            ("direct_drop_only", &b"Drop teardown"[..]),
            ("threaded_drop_only", &b"Threaded drop"[..]),
        ] {
            let (stdout_bytes, socket_bytes) = run_child(mode)?;
            assert!(
                stdout_bytes.is_empty(),
                "{mode} must write zero bytes to stdout on drop, got {} bytes",
                stdout_bytes.len()
            );
            assert!(contains_subslice(&socket_bytes, expected_text));
            assert!(contains_subslice(&socket_bytes, b"\x1b[?1049l"));
            assert!(contains_subslice(&socket_bytes, b"\x1b[?25h"));
        }

        let (probe_stdout, probe_socket) = run_child("query_and_pixel_probe")?;
        assert_eq!(
            probe_stdout.as_slice(),
            b"",
            "custom-writer capability and pixel probes must write nothing to stdout"
        );
        assert!(contains_subslice(&probe_socket, b"\x1b[?2027$p"));
        assert!(contains_subslice(&probe_socket, b"\x1b[14t"));

        let (iso_stdout, iso_socket) = run_child("split_and_unmanaged_isolation")?;
        assert_eq!(
            iso_stdout.as_slice(),
            b"",
            "unmanaged and split-footer custom-writer renderers must write nothing to stdout"
        );
        assert!(contains_subslice(&iso_socket, b"Iso unmanaged"));
        assert!(contains_subslice(&iso_socket, b"Iso footer"));

        // Writer error propagation: a closed peer socket fails startup and present cleanly.
        let (reader_closed, writer_closed) = UnixStream::pair()?;
        drop(reader_closed);
        let startup_err =
            Renderer::new_with_writer(24, 4, managed_options(), Box::new(writer_closed));
        assert!(
            startup_err.is_err(),
            "closed socket must propagate write error during managed startup"
        );

        let (reader_mid, writer_mid) = UnixStream::pair()?;
        let mut renderer = Renderer::new_unmanaged_with_writer(24, 4, Box::new(writer_mid))?;
        drop(reader_mid);
        renderer
            .buffer()
            .draw_text(0, 0, "Fail write", Style::fg(Rgba::WHITE));
        let present_err = renderer.present();
        assert!(
            present_err.is_err(),
            "closed socket must propagate write error during present"
        );
        Ok(())
    }
}
