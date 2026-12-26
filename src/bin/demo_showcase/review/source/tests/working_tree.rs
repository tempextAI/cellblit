use super::*;

pub fn apply_working_tree_changes(root: &Path) -> Result<(), ReviewSourceError> {
    write(root, "mod.txt", b"after\nsecond\n")?;
    write(root, "added.txt", b"added\n")?;
    git(root, &["add", "added.txt"])?;
    fs::remove_file(root.join("gone.txt"))?;
    fs::rename(root.join("old.txt"), root.join("new.txt"))?;
    // A rename only carries both paths once the pair is staged.
    git(root, &["add", "-A", "--", "old.txt", "new.txt"])?;
    write(root, "binmod.dat", &[0, 9, 2])?;
    fs::remove_file(root.join("bindel.dat"))?;
    write(root, "space name.txt", b"one\nTWO\n")?;
    write(root, "unic\u{f6}d\u{e9} \u{3b1}.rs", b"fn b() {}\n")?;
    write(root, "nonl1.txt", b"a\nb\n")?;
    write(root, "nonl2.txt", b"c\nl")?;
    fs::remove_file(root.join("sub/nested.txt"))?;
    write(root, ".gitignore", b"ignored.txt\n")?;
    write(root, "ignored.txt", b"secret\n")?;
    write(root, "untracked.txt", b"u1\nu2")?;
    write(root, "untracked_bin.dat", &[0, 5, 6])?;
    write(root, "empty.txt", b"")?;
    Ok(())
}

pub fn assert_tracked_working_tree_files(
    files: &[TypedFilePatch],
) -> Result<(), ReviewSourceError> {
    let modified = find_file(files, "mod.txt")
        .ok_or(ReviewSourceError::InvalidMetadata("modified tracked file"))?;
    assert_eq!(modified.status, PatchStatus::Modified);
    assert_eq!(
        rows_of(modified),
        &[
            TypedRow::Deletion("before".to_owned()),
            TypedRow::Addition("after".to_owned()),
            TypedRow::Addition("second".to_owned()),
        ]
    );
    let deleted = find_file(files, "gone.txt")
        .ok_or(ReviewSourceError::InvalidMetadata("deleted tracked file"))?;
    assert_eq!(deleted.status, PatchStatus::Deleted);
    assert!(deleted.old_path.is_some() && deleted.new_path.is_none());
    let renamed =
        find_file(files, "new.txt").ok_or(ReviewSourceError::InvalidMetadata("renamed target"))?;
    assert_eq!(renamed.status, PatchStatus::Renamed);
    assert_eq!(
        renamed.old_path.as_ref().map(RepoPath::as_str),
        Some("old.txt")
    );
    assert_eq!(
        renamed.new_path.as_ref().map(RepoPath::as_str),
        Some("new.txt")
    );
    let binary_modified = find_file(files, "binmod.dat")
        .ok_or(ReviewSourceError::InvalidMetadata("modified binary"))?;
    assert_eq!(binary_modified.status, PatchStatus::Binary);
    assert!(binary_modified.binary && binary_modified.hunks.is_empty());
    let binary_deleted = find_file(files, "bindel.dat")
        .ok_or(ReviewSourceError::InvalidMetadata("deleted binary"))?;
    assert_eq!(binary_deleted.status, PatchStatus::Deleted);
    assert!(binary_deleted.binary && binary_deleted.hunks.is_empty());
    let spaced = find_file(files, "space name.txt")
        .ok_or(ReviewSourceError::InvalidMetadata("spaced tracked path"))?;
    assert_eq!(spaced.status, PatchStatus::Modified);
    let unicode = find_file(files, "unic\u{f6}d\u{e9} \u{3b1}.rs")
        .ok_or(ReviewSourceError::InvalidMetadata("unicode path"))?;
    assert_eq!(unicode.status, PatchStatus::Modified);
    let old_marker = find_file(files, "nonl1.txt")
        .ok_or(ReviewSourceError::InvalidMetadata("old no-newline file"))?;
    assert_eq!(
        rows_of(old_marker),
        &[
            TypedRow::Context("a".to_owned()),
            TypedRow::Deletion("b".to_owned()),
            TypedRow::OldNoNewline,
            TypedRow::Addition("b".to_owned()),
        ]
    );
    let new_marker = find_file(files, "nonl2.txt")
        .ok_or(ReviewSourceError::InvalidMetadata("new no-newline file"))?;
    assert_eq!(
        rows_of(new_marker),
        &[
            TypedRow::Context("c".to_owned()),
            TypedRow::Deletion("l".to_owned()),
            TypedRow::Addition("l".to_owned()),
            TypedRow::NewNoNewline,
        ]
    );
    let staged = find_file(files, "added.txt")
        .ok_or(ReviewSourceError::InvalidMetadata("staged added file"))?;
    assert_eq!(staged.status, PatchStatus::Added);
    assert_eq!(rows_of(staged), &[TypedRow::Addition("added".to_owned())]);
    let nested = find_file(files, "sub/nested.txt")
        .ok_or(ReviewSourceError::InvalidMetadata("nested deleted file"))?;
    assert_eq!(nested.status, PatchStatus::Deleted);
    Ok(())
}

pub fn assert_untracked_working_tree_files(
    files: &[TypedFilePatch],
) -> Result<(), ReviewSourceError> {
    let untracked = find_file(files, "untracked.txt")
        .ok_or(ReviewSourceError::InvalidMetadata("untracked text file"))?;
    assert_eq!(untracked.status, PatchStatus::Added);
    assert_eq!(untracked.old_path, None);
    assert_eq!(untracked.hunks.len(), 1);
    assert_eq!(untracked.hunks[0].old_start, 0);
    assert_eq!(untracked.hunks[0].old_count, 0);
    assert_eq!(untracked.hunks[0].new_start, 1);
    assert_eq!(untracked.hunks[0].new_count, 2);
    assert_eq!(
        rows_of(untracked),
        &[
            TypedRow::Addition("u1".to_owned()),
            TypedRow::Addition("u2".to_owned()),
            TypedRow::NewNoNewline,
        ]
    );
    let untracked_binary = find_file(files, "untracked_bin.dat")
        .ok_or(ReviewSourceError::InvalidMetadata("untracked binary"))?;
    assert_eq!(untracked_binary.status, PatchStatus::Added);
    assert!(untracked_binary.binary && untracked_binary.hunks.is_empty());
    let empty = find_file(files, "empty.txt")
        .ok_or(ReviewSourceError::InvalidMetadata("untracked empty file"))?;
    assert_eq!(empty.status, PatchStatus::Added);
    assert!(!empty.binary);
    assert!(
        empty.hunks.is_empty(),
        "expected empty, got {:?}",
        empty.hunks
    );
    assert!(
        find_file(files, ".gitignore").is_some(),
        "untracked ignore list"
    );
    assert!(
        find_file(files, "ignored.txt").is_none(),
        "excluded files must not be discovered"
    );
    Ok(())
}

pub fn working_tree_completeness_contract(fixture: &Fixture) -> Result<(), ReviewSourceError> {
    apply_working_tree_changes(&fixture.repo.repo())?;
    let candidate = fixture
        .adapter
        .load(&request(&fixture.workspace, limits(), 1, 2))?;
    assert_eq!(candidate.expected_source_revision(), 1);
    assert_eq!(candidate.invocation_id(), InvocationId(2));
    let artifact = candidate.artifact();
    assert_eq!(artifact.source_revision(), 2);
    assert_eq!(
        artifact.comparison().base,
        ReviewRevisionV1::GitObject(fixture.base.clone())
    );
    assert_eq!(artifact.artifact_sha256_hex().len(), 64);
    let files = artifact.files();
    assert!(
        files
            .windows(2)
            .all(|pair| pair[0].sort_key() <= pair[1].sort_key()),
        "files must be deterministically sorted"
    );
    assert_tracked_working_tree_files(files)?;
    assert_untracked_working_tree_files(files)?;
    Ok(())
}

pub fn untracked_bounds_and_confinement_contract() -> Result<(), ReviewSourceError> {
    let temp = TempRepo::new("untracked-bounds")?;
    let root = temp.repo();
    fs::create_dir_all(&root)?;
    write(&root, "one.bin", &[1; 40])?;
    write(&root, "two.bin", &[2; 40])?;
    let confined = ConfinedRoot::open(&root)?;
    let mut bounded = limits();
    bounded.max_bytes = 64;
    assert_eq!(
        append_untracked(
            b"one.bin\0two.bin\0",
            &root,
            &confined,
            bounded,
            Instant::now(),
            &CancellationToken::default(),
            &mut Vec::new()
        ),
        Err(ReviewSourceError::BoundExceeded("bytes")),
        "untracked source bytes must share one aggregate read budget"
    );

    write(&root, "growing.bin", &[3; 65])?;
    assert_eq!(
        append_untracked(
            b"growing.bin\0",
            &root,
            &confined,
            bounded,
            Instant::now(),
            &CancellationToken::default(),
            &mut Vec::new()
        ),
        Err(ReviewSourceError::BoundExceeded("bytes")),
        "a file larger than the read budget must stop after max_bytes + 1"
    );

    write(&root, "cancelled.txt", b"cancelled\n")?;
    let cancellation = CancellationToken::default();
    cancellation.cancel();
    assert_eq!(
        parse_patch_for_request(b"", &root, limits(), Instant::now(), &cancellation),
        Err(ReviewSourceError::Cancelled),
        "an empty patch must still honor cancellation"
    );
    assert_eq!(
        append_untracked(
            b"",
            &root,
            &confined,
            limits(),
            Instant::now(),
            &cancellation,
            &mut Vec::new()
        ),
        Err(ReviewSourceError::Cancelled),
        "an empty untracked list must still honor cancellation"
    );
    assert_eq!(
        append_untracked(
            b"cancelled.txt\0",
            &root,
            &confined,
            limits(),
            Instant::now(),
            &cancellation,
            &mut Vec::new()
        ),
        Err(ReviewSourceError::Cancelled)
    );
    let mut expired = limits();
    expired.deadline = Duration::from_millis(1);
    let started = Instant::now();
    thread::sleep(Duration::from_millis(2));
    assert_eq!(
        append_untracked(
            b"cancelled.txt\0",
            &root,
            &confined,
            expired,
            started,
            &CancellationToken::default(),
            &mut Vec::new()
        ),
        Err(ReviewSourceError::Timeout)
    );

    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::symlink;

        let fifo = root.join("blocked.fifo");
        let fifo_name = CString::new(fifo.as_os_str().as_bytes())
            .map_err(|_| ReviewSourceError::InvalidMetadata("fifo path"))?;
        // SAFETY: `fifo_name` is a valid NUL-terminated path and `mkfifo`
        // only creates that filesystem entry with the supplied mode.
        if unsafe { libc::mkfifo(fifo_name.as_ptr(), 0o600) } == -1 {
            return Err(io::Error::last_os_error().into());
        }
        assert_eq!(
            append_untracked(
                b"blocked.fifo\0",
                &root,
                &confined,
                limits(),
                Instant::now(),
                &CancellationToken::default(),
                &mut Vec::new()
            ),
            Err(ReviewSourceError::InvalidMetadata("untracked regular file")),
            "nonblocking open plus fstat must reject a FIFO without hanging"
        );

        let external = temp.base.join("outside");
        fs::create_dir_all(&external)?;
        write(&external, "escaped.txt", b"outside\n")?;
        symlink(&external, root.join("linked"))?;
        assert!(matches!(
            append_untracked(
                b"linked/escaped.txt\0",
                &root,
                &confined,
                limits(),
                Instant::now(),
                &CancellationToken::default(),
                &mut Vec::new()
            ),
            Err(ReviewSourceError::SymlinkRejected(_))
        ));
    }
    Ok(())
}

pub fn limits_and_typed_failures_contract(fixture: &Fixture) -> Result<(), ReviewSourceError> {
    let load = |limits: ReviewSourceLimitsV1| {
        fixture
            .adapter
            .load(&request(&fixture.workspace, limits, 1, 2))
    };
    let mut low = limits();
    low.max_files = 1;
    assert_eq!(load(low), Err(ReviewSourceError::BoundExceeded("files")));
    let mut low = limits();
    low.max_bytes = 64;
    assert_eq!(load(low), Err(ReviewSourceError::BoundExceeded("bytes")));
    let mut low = limits();
    low.max_lines = 1;
    assert_eq!(load(low), Err(ReviewSourceError::BoundExceeded("lines")));
    let mut low = limits();
    low.max_hunks = 1;
    assert_eq!(load(low), Err(ReviewSourceError::BoundExceeded("hunks")));
    let mut low = limits();
    low.max_process_output = 8;
    assert_eq!(
        load(low),
        Err(ReviewSourceError::BoundExceeded("process output"))
    );
    let mut zero = limits();
    zero.max_files = 0;
    assert_eq!(load(zero), Err(ReviewSourceError::InvalidLimits));

    let mut bad = request(&WorkspaceId::new("other")?, limits(), 1, 2);
    assert!(matches!(
        fixture.adapter.load(&bad),
        Err(ReviewSourceError::InvalidMetadata("workspace id"))
    ));
    bad = request(&fixture.workspace, limits(), 1, 0);
    assert!(matches!(
        fixture.adapter.load(&bad),
        Err(ReviewSourceError::InvalidMetadata("invocation id"))
    ));
    bad = request(&fixture.workspace, limits(), 1, 2);
    bad.comparison.target = ReviewRevisionV1::GitObject("x".to_owned());
    assert!(matches!(
        fixture.adapter.load(&bad),
        Err(ReviewSourceError::InvalidMetadata("target"))
    ));
    bad = request(&fixture.workspace, limits(), 1, 2);
    bad.comparison.base = ReviewRevisionV1::GitObject("bad".to_owned());
    assert!(matches!(
        fixture.adapter.load(&bad),
        Err(ReviewSourceError::InvalidMetadata("base"))
    ));
    Ok(())
}

pub fn reload_atomicity_contract(fixture: &Fixture) -> Result<(), ReviewSourceError> {
    let before = fixture.current.clone();
    let candidate = fixture
        .adapter
        .load(&request(&fixture.workspace, limits(), 1, 3))?;
    assert_eq!(
        accept_reload(
            Some(&fixture.current),
            InvocationId(9),
            &candidate,
            limits()
        ),
        Err(ReviewSourceError::StaleInvocation)
    );
    let stale = fixture
        .adapter
        .load(&request(&fixture.workspace, limits(), 7, 3))?;
    assert_eq!(
        accept_reload(Some(&fixture.current), InvocationId(3), &stale, limits()),
        Err(ReviewSourceError::StaleRevision)
    );
    let mut tampered = candidate.clone();
    tampered.artifact.artifact_sha256 = [0_u8; 32];
    assert_eq!(
        accept_reload(Some(&fixture.current), InvocationId(3), &tampered, limits()),
        Err(ReviewSourceError::DigestMismatch)
    );
    let mut wrong_limits = limits();
    wrong_limits.max_bytes = 64;
    assert_eq!(
        accept_reload(
            Some(&fixture.current),
            InvocationId(3),
            &candidate,
            wrong_limits
        ),
        Err(ReviewSourceError::BoundExceeded("bytes"))
    );
    let mut wrong_limits = limits();
    wrong_limits.max_files = 1;
    assert_eq!(
        accept_reload(
            Some(&fixture.current),
            InvocationId(3),
            &candidate,
            wrong_limits
        ),
        Err(ReviewSourceError::BoundExceeded("files"))
    );
    let mut wrong_limits = limits();
    wrong_limits.max_hunks = 1;
    assert_eq!(
        accept_reload(
            Some(&fixture.current),
            InvocationId(3),
            &candidate,
            wrong_limits
        ),
        Err(ReviewSourceError::BoundExceeded("hunks"))
    );
    let mut wrong_limits = limits();
    wrong_limits.max_lines = 1;
    assert_eq!(
        accept_reload(
            Some(&fixture.current),
            InvocationId(3),
            &candidate,
            wrong_limits
        ),
        Err(ReviewSourceError::BoundExceeded("lines"))
    );
    assert_eq!(
        fixture.current, before,
        "every rejection must leave the current artifact unchanged"
    );
    let swapped = accept_reload(
        Some(&fixture.current),
        InvocationId(3),
        &candidate,
        limits(),
    )?;
    assert_eq!(swapped, *candidate.artifact());
    assert_eq!(swapped.source_revision(), 2);

    let initial = fixture
        .adapter
        .load(&request(&fixture.workspace, limits(), 0, 4))?;
    assert_eq!(
        accept_reload(None, InvocationId(4), &initial, limits())?.source_revision(),
        1
    );
    let not_initial = fixture
        .adapter
        .load(&request(&fixture.workspace, limits(), 5, 5))?;
    assert_eq!(
        accept_reload(None, InvocationId(5), &not_initial, limits()),
        Err(ReviewSourceError::StaleRevision)
    );

    // A synthetic SHA-256-length base produces a full 64-hex identity.
    let synthetic = make_artifact(
        ReviewComparisonV1 {
            base: ReviewRevisionV1::GitObject("ab".repeat(32)),
            target: ReviewRevisionV1::WorkingTree,
        },
        Vec::new(),
        1,
        limits(),
    )?;
    assert_eq!(synthetic.artifact_sha256_hex().len(), 64);
    let synthetic_candidate = ReloadCandidate {
        invocation_id: InvocationId(6),
        expected_source_revision: 0,
        artifact: synthetic,
    };
    assert_eq!(
        accept_reload(None, InvocationId(6), &synthetic_candidate, limits())?
            .artifact_sha256_hex()
            .len(),
        64
    );
    Ok(())
}

/// Timeout, cancellation after process start, and continuous-output
/// overflow each complete well inside a generous bound, kill the process
/// group (including grandchildren), and reap the direct child.
pub fn process_lifecycle_contract() -> Result<(), ReviewSourceError> {
    let generous = Duration::from_secs(10);
    let reaped = |child: &mut Child| -> Result<(), ReviewSourceError> {
        assert!(
            child.try_wait()?.is_some(),
            "the direct child must be reaped"
        );
        Ok(())
    };

    let exact_output = ReviewSourceLimitsV1 {
        max_process_output: 2,
        ..limits()
    };
    for _ in 0..16 {
        let mut child = spawn_shell("printf x; printf y >&2")?;
        assert_eq!(
            run_bounded(&mut child, exact_output, &CancellationToken::default())?,
            b"x",
            "actual combined bytes at the limit must not false-overflow"
        );
        reaped(&mut child)?;
    }
    let mut child = spawn_shell("printf xx; printf yy >&2")?;
    assert_eq!(
        run_bounded(
            &mut child,
            ReviewSourceLimitsV1 {
                max_process_output: 3,
                ..limits()
            },
            &CancellationToken::default()
        ),
        Err(ReviewSourceError::BoundExceeded("process output"))
    );
    reaped(&mut child)?;

    let started = Instant::now();
    let mut child = spawn_shell("printf actual-stderr >&2; exit 7")?;
    match run_bounded(&mut child, limits(), &CancellationToken::default()) {
        Err(ReviewSourceError::Process(message)) => {
            assert!(message.contains("actual-stderr"), "stderr: {message}");
        }
        other => {
            return Err(ReviewSourceError::Process(format!(
                "expected a stderr-driven process error, got {other:?}"
            )));
        }
    }
    reaped(&mut child)?;
    assert!(started.elapsed() < generous);

    let started = Instant::now();
    let mut child = spawn_shell("sleep 30 & sleep 30")?;
    let short = ReviewSourceLimitsV1 {
        deadline: Duration::from_millis(100),
        ..limits()
    };
    assert_eq!(
        run_bounded(&mut child, short, &CancellationToken::default()),
        Err(ReviewSourceError::Timeout)
    );
    reaped(&mut child)?;
    assert!(started.elapsed() < generous);

    // Closing both streams before the process exits must not restart the
    // deadline while the parent waits for process termination.
    let started = Instant::now();
    let mut child = spawn_shell("sleep 0.15; exec 1>&- 2>&-; sleep 30")?;
    let one_deadline = ReviewSourceLimitsV1 {
        deadline: Duration::from_millis(250),
        ..limits()
    };
    assert_eq!(
        run_bounded(&mut child, one_deadline, &CancellationToken::default()),
        Err(ReviewSourceError::Timeout)
    );
    reaped(&mut child)?;
    assert!(
        started.elapsed() < Duration::from_millis(375),
        "the stream and wait phases must share one deadline"
    );

    let started = Instant::now();
    let mut child = spawn_shell("sleep 30")?;
    let cancellation = CancellationToken::default();
    let cancel_later = cancellation.clone();
    let cancel_thread = thread::spawn(move || {
        thread::sleep(Duration::from_millis(150));
        cancel_later.cancel();
    });
    let cancelled = run_bounded(&mut child, limits(), &cancellation);
    cancel_thread
        .join()
        .map_err(|_| ReviewSourceError::Process("cancellation thread panic".to_owned()))?;
    assert_eq!(cancelled, Err(ReviewSourceError::Cancelled));
    reaped(&mut child)?;
    assert!(started.elapsed() < generous);

    let started = Instant::now();
    let mut child = spawn_shell("while true; do printf 0123456789; done")?;
    let low_output = ReviewSourceLimitsV1 {
        max_process_output: 64,
        ..limits()
    };
    assert_eq!(
        run_bounded(&mut child, low_output, &CancellationToken::default()),
        Err(ReviewSourceError::BoundExceeded("process output"))
    );
    reaped(&mut child)?;
    assert!(started.elapsed() < generous);
    Ok(())
}
