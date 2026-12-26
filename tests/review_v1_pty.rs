//! Real-PTY acceptance for the default-off `demo_showcase --review-v1` path
//! (PRS-V1 01-02 Task 3).
//!
//! The binary runs in a pseudo-terminal from inside a temporary Git
//! repository. Input goes in as terminal bytes; output is parsed by `vt100`.
//! The review writes one `REVIEW_V1_STATE` line to stderr after each handled
//! event; stderr goes to a file, and every step waits for its line before it
//! reads the screen. Every wait has a deadline, and a failed test kills and
//! reaps the child.

#![cfg(feature = "pty-tests")]

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const STEP_WAIT: Duration = Duration::from_secs(20);
const EXIT_WAIT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(20);

const F6: &[u8] = b"\x1b[17~";
const HOSTILE_TITLE: &[u8] = b"\x1b]0;PWNED\x07";
const HOSTILE_CLEAR: &[u8] = b"\x1b[2J";

fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Review Fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
        .env("GIT_COMMITTER_NAME", "Review Fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
        .output()
        .expect("run git");
    assert!(output.status.success(), "git {args:?} failed");
}

fn long_text(changed: bool) -> String {
    (0..200)
        .map(|line| {
            if changed && line % 40 == 10 {
                format!("changed line {line}\n")
            } else {
                format!("line {line}\n")
            }
        })
        .collect()
}

/// `a_hostile.txt` (modified; its new lines hold terminal control
/// sequences), `b_long.txt` (200 lines, five separate hunks), `c_added.txt`
/// and `dir/nested.txt` (added).
fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("temporary directory");
    let root = dir.path();
    git(root, &["init", "-q", "-b", "main"]);
    fs::write(root.join("a_hostile.txt"), "plain\n").expect("write");
    fs::write(root.join("b_long.txt"), long_text(false)).expect("write");
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "base"]);
    let mut hostile = b"plain\ntitle ".to_vec();
    hostile.extend_from_slice(HOSTILE_TITLE);
    hostile.extend_from_slice(b"\nclear ");
    hostile.extend_from_slice(HOSTILE_CLEAR);
    hostile.extend_from_slice("\nc1 \u{9b}31m red\n".as_bytes());
    fs::write(root.join("a_hostile.txt"), hostile).expect("write");
    fs::write(root.join("b_long.txt"), long_text(true)).expect("write");
    fs::write(root.join("c_added.txt"), "added\n").expect("write");
    fs::create_dir(root.join("dir")).expect("mkdir");
    fs::write(root.join("dir/nested.txt"), "nested\n").expect("write");
    dir
}

/// Every file under `root`, `.git` included, plus `git status --porcelain`.
fn repository_state(root: &Path) -> (BTreeMap<PathBuf, Vec<u8>>, String) {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(dir).expect("read directory") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                walk(base, &path, out);
            } else {
                let relative = path.strip_prefix(base).expect("relative").to_path_buf();
                out.insert(relative, fs::read(&path).expect("read file"));
            }
        }
    }
    let mut files = BTreeMap::new();
    walk(root, root, &mut files);
    let status = Command::new("git")
        .current_dir(root)
        .args(["status", "--porcelain=v1", "-z", "--untracked-files=all"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .expect("git status");
    (files, String::from_utf8_lossy(&status.stdout).into_owned())
}

/// One `demo_showcase` process in a PTY.
struct Session {
    child: Box<dyn Child + Send + Sync>,
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    raw: Arc<Mutex<Vec<u8>>>,
    parser: Arc<Mutex<vt100::Parser>>,
    stderr_path: PathBuf,
    markers_seen: usize,
    _stderr_dir: tempfile::TempDir,
}

impl Session {
    fn start(cwd: &Path, args: &[&str], cols: u16, rows: u16) -> Self {
        let stderr_dir = tempfile::tempdir().expect("stderr directory");
        let stderr_path = stderr_dir.path().join("stderr.log");
        let pair = native_pty_system()
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("open PTY");
        // `sh` sends stderr to a file so the state lines stay off the screen;
        // `exec` replaces the shell, so the child is the binary itself.
        let mut command = CommandBuilder::new("/bin/sh");
        command.arg("-c");
        command.arg("exec \"$0\" \"$@\" 2>\"$REVIEW_STDERR\"");
        command.arg(env!("CARGO_BIN_EXE_demo_showcase"));
        for arg in args {
            command.arg(arg);
        }
        command.cwd(cwd);
        command.env("REVIEW_STDERR", &stderr_path);
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        command.env("LANG", "C.UTF-8");
        command.env("LC_ALL", "C.UTF-8");
        command.env("GIT_CONFIG_GLOBAL", "/dev/null");
        command.env("GIT_CONFIG_NOSYSTEM", "1");
        let child = pair.slave.spawn_command(command).expect("spawn in PTY");
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader().expect("PTY reader");
        let writer = pair.master.take_writer().expect("PTY writer");
        let raw = Arc::new(Mutex::new(Vec::new()));
        let parser = Arc::new(Mutex::new(vt100::Parser::new(
            std::num::NonZeroU16::new(rows).unwrap_or(std::num::NonZeroU16::MIN),
            std::num::NonZeroU16::new(cols).unwrap_or(std::num::NonZeroU16::MIN),
            0,
        )));
        let (raw_in, parser_in) = (Arc::clone(&raw), Arc::clone(&parser));
        thread::spawn(move || {
            let mut buf = [0_u8; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                raw_in.lock().expect("raw").extend_from_slice(&buf[..n]);
                parser_in.lock().expect("parser").process(&buf[..n]);
            }
        });
        Self {
            child,
            master: pair.master,
            writer,
            raw,
            parser,
            stderr_path,
            markers_seen: 0,
            _stderr_dir: stderr_dir,
        }
    }

    fn stderr(&self) -> String {
        fs::read_to_string(&self.stderr_path).unwrap_or_default()
    }

    fn state_lines(&self) -> Vec<String> {
        self.stderr()
            .lines()
            .filter(|line| line.starts_with("REVIEW_V1_STATE "))
            .map(str::to_owned)
            .collect()
    }

    fn screen(&self) -> String {
        self.parser.lock().expect("parser").screen().contents()
    }

    fn stop_and_diagnostics(&mut self) -> String {
        let _ = self.child.kill();
        let _ = self.child.wait();
        format!(
            "--- screen ---\n{}\n--- stderr ---\n{}",
            self.screen(),
            self.stderr()
        )
    }

    fn send(&mut self, bytes: &[u8]) {
        self.writer.write_all(bytes).expect("write to PTY");
        self.writer.flush().expect("flush PTY");
    }

    /// Wait for the next state line that holds every `needle`, skipping
    /// earlier lines. Returns that line.
    fn wait_state(&mut self, needles: &[&str]) -> String {
        let deadline = Instant::now() + STEP_WAIT;
        loop {
            let lines = self.state_lines();
            for (index, line) in lines.iter().enumerate().skip(self.markers_seen) {
                if needles.iter().all(|needle| line.contains(needle)) {
                    self.markers_seen = index + 1;
                    return line.clone();
                }
            }
            assert!(
                Instant::now() <= deadline,
                "no state line with {needles:?}\n{}",
                self.stop_and_diagnostics()
            );
            thread::sleep(POLL);
        }
    }

    /// Send `bytes`, then wait for the state line they cause.
    fn key(&mut self, bytes: &[u8], needles: &[&str]) -> String {
        self.send(bytes);
        self.wait_state(needles)
    }

    fn wait_screen(&mut self, text: &str) {
        let deadline = Instant::now() + STEP_WAIT;
        while !self.screen().contains(text) {
            assert!(
                Instant::now() <= deadline,
                "screen never showed {text:?}\n{}",
                self.stop_and_diagnostics()
            );
            thread::sleep(POLL);
        }
    }

    fn wait_screen_gone(&mut self, text: &str) {
        let deadline = Instant::now() + STEP_WAIT;
        while self.screen().contains(text) {
            assert!(
                Instant::now() <= deadline,
                "screen still shows {text:?}\n{}",
                self.stop_and_diagnostics()
            );
            thread::sleep(POLL);
        }
    }

    fn resize(&mut self, cols: u16, rows: u16, needles: &[&str]) -> String {
        self.parser.lock().expect("parser").screen_mut().set_size(
            std::num::NonZeroU16::new(rows).unwrap_or(std::num::NonZeroU16::MIN),
            std::num::NonZeroU16::new(cols).unwrap_or(std::num::NonZeroU16::MIN),
        );
        self.master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("resize PTY");
        self.wait_state(needles)
    }

    fn wait_exit(&mut self) -> u32 {
        let deadline = Instant::now() + EXIT_WAIT;
        loop {
            if let Some(status) = self.child.try_wait().expect("wait") {
                return status.exit_code();
            }
            assert!(
                Instant::now() <= deadline,
                "child did not exit\n{}",
                self.stop_and_diagnostics()
            );
            thread::sleep(POLL);
        }
    }

    fn raw(&self) -> Vec<u8> {
        self.raw.lock().expect("raw").clone()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

const ARGS: &[&str] = &["--review-v1", "--no-cap-queries", "--no-mouse"];

fn assert_default_off_pty(root: &Path) {
    // Default-off: F6 without the flag opens nothing and writes no marker.
    let mut plain = Session::start(root, &["--no-cap-queries", "--no-mouse"], 80, 24);
    plain.wait_screen("Overview");
    plain.send(F6);
    thread::sleep(Duration::from_millis(300));
    assert!(!plain.screen().contains("Unified diff"));
    plain.send(b"\x11");
    assert_eq!(plain.wait_exit(), 0, "default run exit code");
    assert!(
        !plain.stderr().contains("REVIEW"),
        "default run wrote a review marker"
    );
}

fn verify_toggle_and_hostile_diff(s: &mut Session) {
    s.wait_state(&["reason=ready", "valid=true", "visible=false"]);
    s.wait_screen("Overview");
    assert!(
        !s.screen().contains("Unified diff"),
        "review shown before F6"
    );

    // F6 shows, hides and shows again.
    s.key(
        F6,
        &["reason=toggle", "visible=true", "presentation=unified"],
    );
    s.wait_screen("Unified diff");
    s.key(F6, &["reason=toggle", "visible=false"]);
    s.wait_screen_gone("Unified diff");
    s.key(F6, &["reason=toggle", "visible=true"]);
    s.wait_screen("Unified diff");

    // Open the hostile file. Its control sequences draw as named markers;
    // the payload bytes never reach the terminal.
    s.key(b"\r", &["reason=review.tree-open", "focus=diff"]);
    s.wait_screen("<C0:ESC>]0;PWNED<C0:BEL>");
    s.wait_screen("<C0:ESC>[2J");
    s.wait_screen("<C1:CSI>31m");
    let raw = s.raw();
    assert!(
        !contains(&raw, HOSTILE_TITLE),
        "title payload reached the PTY"
    );
    assert!(
        !contains(&raw, b"PWNED\x07"),
        "title payload reached the PTY"
    );
    assert!(
        !contains(&raw, "\u{9b}".as_bytes()),
        "C1 CSI reached the PTY"
    );
    assert!(
        s.screen().contains("Unified diff"),
        "clear payload erased screen"
    );

    // Hunk decisions are recorded and cleared.
    s.wait_screen("decisions 0");
    s.key(b"a", &["reason=review.hunk-accept"]);
    s.wait_screen("decisions 1");
    s.key(b"r", &["reason=review.hunk-reject"]);
    s.wait_screen("decisions 1");
    s.key(b"x", &["reason=review.hunk-clear-decision"]);
    s.wait_screen("decisions 0");
}

fn verify_tree_navigation_and_search(s: &mut Session) {
    // Tree navigation to the long file; hunk and scroll routes in the diff.
    s.key(b"\x1b1", &["reason=review.focus-tree", "focus=tree"]);
    s.key(b"\x1b[B", &["reason=review.tree-next"]);
    s.key(b"\r", &["reason=review.tree-open", "focus=diff"]);
    s.wait_screen("changed line 10");
    s.key(b"]", &["reason=review.diff-next-hunk"]);
    s.wait_screen("changed line 50");
    s.key(b"]", &["reason=review.diff-next-hunk"]);
    s.key(b"[", &["reason=review.diff-previous-hunk"]);
    s.key(b"j", &["reason=review.scroll-down"]);
    s.key(b"k", &["reason=review.scroll-up"]);
    s.key(b"\x1b[6~", &["reason=review.page-down"]);
    s.key(b"\x1b[5~", &["reason=review.page-up"]);
    s.key(b"\x1b2", &["reason=review.focus-diff", "focus=diff"]);

    // Tree: previous, folder toggle.
    s.key(b"\x1b1", &["reason=review.focus-tree"]);
    s.key(b"\x1b[A", &["reason=review.tree-previous"]);
    for _ in 0..3 {
        s.key(b"\x1b[B", &["reason=review.tree-next"]);
    }
    s.key(b" ", &["reason=review.tree-toggle"]);
    s.wait_screen("nested.txt");

    // Search: start, edit with a correction, submit, next, previous.
    s.key(b"/", &["reason=search-start", "search_editing=true"]);
    for byte in b"nestx" {
        s.key(&[*byte], &["reason=search-edit"]);
    }
    s.key(b"\x7f", &["reason=search-edit"]);
    s.key(b"\r", &["reason=search-submit", "search_editing=false"]);
    s.key(b"n", &["reason=review.search-next"]);
    s.key(b"N", &["reason=review.search-previous"]);
    s.key(b"/", &["reason=search-start"]);
    s.key(b"\x1b", &["reason=search-cancel", "search_editing=false"]);
    // The submitted query still filters the tree; clear it.
    s.wait_screen_gone("c_added.txt");
    s.key(b"/", &["reason=search-start"]);
    for _ in 0..4 {
        s.key(b"\x7f", &["reason=search-edit"]);
    }
    s.key(b"\r", &["reason=search-submit"]);
    s.wait_screen("c_added.txt");
}

fn verify_reload_and_error_recovery(
    s: &mut Session,
    root: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    // Reload after an outside edit: the new line appears and the source
    // revision advances; the open file stays open.
    s.key(b"\x1b1", &["reason=review.focus-tree"]);
    for _ in 0..4 {
        s.send(b"\x1b[A");
        s.wait_state(&["reason=review.tree-"]);
    }
    s.key(b"\r", &["reason=review.tree-open"]);
    s.wait_screen("<C0:ESC>]0;PWNED");
    let hostile_path = root.join("a_hostile.txt");
    let hostile_bytes = fs::read(&hostile_path)?;
    let mut edited = b"reload edit\n".to_vec();
    edited.extend_from_slice(&hostile_bytes);
    fs::write(&hostile_path, &edited)?;
    s.key(
        b"\x0c",
        &["reason=review.source-reload", "source_revision=2"],
    );
    s.wait_screen("reload edit");
    fs::write(&hostile_path, &hostile_bytes)?;
    s.key(
        b"\x0c",
        &["reason=review.source-reload", "source_revision=3"],
    );
    s.wait_screen_gone("reload edit");

    // A failed reload keeps the prior frame: a path the source rejects (a
    // backslash) makes the reload fail; the open diff stays drawn.
    let invalid = root.join("back\\slash.txt");
    fs::write(&invalid, "x\n")?;
    s.send(b"\x0c");
    s.wait_screen("reload failed");
    assert!(
        s.screen().contains("<C0:ESC>]0;PWNED"),
        "prior frame not kept after a failed reload\n{}",
        s.stop_and_diagnostics()
    );
    fs::remove_file(&invalid)?;
    s.key(b"\x0c", &["reason=review.source-reload", "valid=true"]);
    s.wait_screen_gone("reload failed");
    Ok(())
}

fn verify_responsive_modes_and_shutdown(
    s: &mut Session,
) -> Result<u32, Box<dyn std::error::Error>> {
    // Compact: tab routes, then status-only, then back to Unified.
    s.resize(40, 12, &["reason=resize", "presentation=compact"]);
    s.key(b"\t", &["reason=review.compact-next-tab"]);
    s.key(b"\x1b[Z", &["reason=review.compact-previous-tab"]);
    // Ctrl+1, Ctrl+2 and Ctrl+3 in the CSI-u key encoding pick a tab.
    for (key, tab) in [
        (&b"\x1b[50;5u"[..], "[Diff]"),
        (b"\x1b[51;5u", "[Review]"),
        (b"\x1b[49;5u", "[Tree]"),
    ] {
        s.key(key, &["reason=review.compact-set-tab"]);
        s.wait_screen(tab);
    }
    s.resize(39, 12, &["reason=resize", "presentation=status-only"]);
    s.wait_screen("review: status only");
    s.resize(220, 30, &["reason=resize", "presentation=unified"]);
    s.wait_screen("Unified diff");

    // Escape closes; Ctrl+Q exits 0 and restores the terminal.
    s.key(b"\x1b", &["reason=review.close", "visible=false"]);
    s.wait_screen_gone("Unified diff");
    s.send(b"\x11");
    let exit_code = s.wait_exit();
    thread::sleep(Duration::from_millis(200));
    let raw = s.raw();
    let tail = &raw[raw.len().saturating_sub(4096)..];
    assert!(contains(tail, b"\x1b[?1049l"), "alternate screen not left");
    assert!(contains(tail, b"\x1b[?25h"), "cursor not shown again");
    assert!(
        !s.parser
            .lock()
            .map_err(|_| "parser lock poisoned")?
            .screen()
            .alternate_screen(),
        "terminal still on the alternate screen"
    );
    Ok(exit_code)
}

#[test]
fn review_v1_pty_contract() -> Result<(), Box<dyn std::error::Error>> {
    let repo = fixture();
    let root = repo.path();
    let before = repository_state(root);

    assert_default_off_pty(root);

    // 220 columns: the status line, including the decision count, fits.
    let mut s = Session::start(root, ARGS, 220, 30);
    verify_toggle_and_hostile_diff(&mut s);
    verify_tree_navigation_and_search(&mut s);
    verify_reload_and_error_recovery(&mut s, root)?;
    let exit_code = verify_responsive_modes_and_shutdown(&mut s)?;
    assert_eq!(exit_code, 0, "review run exit code");

    // No step wrote to the repository.
    assert_eq!(
        repository_state(root),
        before,
        "the review changed the repository"
    );
    Ok(())
}
