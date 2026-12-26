use super::*;

#[test]
fn direct_negative_witnesses_for_value_and_patch_parsers() -> Result<(), ReviewSourceError> {
    assert_eq!(
        WorkspaceId::new(""),
        Err(ReviewSourceError::InvalidMetadata("workspace id"))
    );
    assert_eq!(
        InvocationId::new(0),
        Err(ReviewSourceError::InvalidMetadata("invocation id"))
    );
    assert_eq!(
        RepoPath::parse("../escape"),
        Err(ReviewSourceError::InvalidPath("../escape".to_owned()))
    );
    let invalid_limits = ReviewSourceLimitsV1 {
        max_files: 0,
        ..limits()
    };
    assert_eq!(
        invalid_limits.validate(),
        Err(ReviewSourceError::InvalidLimits)
    );
    assert_eq!(
        object_hex_len("unknown"),
        Err(ReviewSourceError::UnsupportedObjectFormat(
            "unknown".to_owned()
        ))
    );
    assert_eq!(
        validate_object_id("ABC", 3),
        Err(ReviewSourceError::InvalidMetadata("object identity"))
    );
    assert_eq!(
        git_text_line(b"missing", "terminator"),
        Err(ReviewSourceError::InvalidMetadata("terminator"))
    );
    assert_eq!(
        split_diff_git_header("\"unterminated"),
        Err(ReviewSourceError::Parse("quoted path end".to_owned()))
    );
    assert_eq!(
        parse_side_path("plain"),
        Err(ReviewSourceError::Parse("git path side prefix".to_owned()))
    );
    assert_eq!(
        parse_hunk("bad @@"),
        Err(ReviewSourceError::Parse("range prefix".to_owned()))
    );
    assert_eq!(
        parse_range("1", '-'),
        Err(ReviewSourceError::Parse("range prefix".to_owned()))
    );
    assert_eq!(
        parse_bare_path("\"unterminated"),
        Err(ReviewSourceError::Parse("quoted path end".to_owned()))
    );
    assert_eq!(
        dequote_git_path("\"\\q\""),
        Err(ReviewSourceError::Parse("git path escape".to_owned()))
    );
    assert_eq!(
        take_quoted("\"unterminated"),
        Err(ReviewSourceError::Parse("quoted path end".to_owned()))
    );
    assert_eq!(
        octal_digit(Some(&b'8')),
        Err(ReviewSourceError::Parse("octal escape".to_owned()))
    );
    assert_eq!(
        strip_diff_side("plain"),
        Err(ReviewSourceError::Parse("git path side prefix".to_owned()))
    );
    assert_eq!(
        parse_patch_guarded(b"\xff", Path::new("/tmp"), limits(), None),
        Err(ReviewSourceError::InvalidMetadata("git diff utf-8"))
    );
    let cancellation = CancellationToken::default();
    cancellation.cancel();
    assert_eq!(
        ensure_request_active(limits(), Instant::now(), &cancellation),
        Err(ReviewSourceError::Cancelled)
    );
    let Some(expired) = Instant::now().checked_sub(Duration::from_secs(1)) else {
        return Ok(());
    };
    assert_eq!(
        remaining_limits(
            ReviewSourceLimitsV1 {
                deadline: Duration::from_millis(1),
                ..limits()
            },
            expired
        ),
        Err(ReviewSourceError::Timeout)
    );
    assert_eq!(
        make_artifact(
            ReviewComparisonV1 {
                base: ReviewRevisionV1::WorkingTree,
                target: ReviewRevisionV1::WorkingTree,
            },
            Vec::new(),
            1,
            limits(),
        ),
        Err(ReviewSourceError::InvalidMetadata("comparison"))
    );
    Ok(())
}

#[test]
fn direct_negative_witnesses_for_filesystem_and_process_boundaries() -> Result<(), ReviewSourceError>
{
    let temp = TempRepo::new("direct-negative")?;
    let root = temp.repo();
    fs::create_dir_all(&root)?;
    assert!(matches!(
        ConfinedRoot::open(&root.join("missing")),
        Err(ReviewSourceError::Io(_))
    ));
    let confined = ConfinedRoot::open(&root)?;
    let missing = RepoPath::parse("missing.txt")?;
    let not_a_directory = root.join("not-a-directory");
    fs::write(&not_a_directory, b"file")?;
    assert!(matches!(
        has_symlink_component(&not_a_directory.join("child")),
        Err(ReviewSourceError::Io(_))
    ));
    assert!(matches!(
        sanitized_git_command(&root.join("missing-git"), &confined, &root, &[]),
        Err(ReviewSourceError::Io(_))
    ));
    assert!(matches!(
        confined.open_regular(&missing),
        Err(ReviewSourceError::Io(_))
    ));
    assert!(matches!(
        ShowcaseGitSourceAdapter::new(WorkspaceId::new("direct")?, PathBuf::from("relative"), None),
        Err(ReviewSourceError::NonCanonicalRoot(_))
    ));
    assert!(matches!(
        ShowcaseGitSourceAdapter::new_with_git_candidates(
            WorkspaceId::new("direct")?,
            PathBuf::from("relative"),
            None,
            &[],
        ),
        Err(ReviewSourceError::NonCanonicalRoot(_))
    ));
    assert!(matches!(
        validate_git_program(Path::new("git")),
        Err(ReviewSourceError::InvalidMetadata("git executable path"))
    ));
    assert!(matches!(
        resolve_git_program(Some(Path::new("git")), &[]),
        Err(ReviewSourceError::InvalidMetadata("git executable path"))
    ));
    let wire = Wire::new(DOMAIN.len())?;
    let file = TypedFilePatch {
        status: PatchStatus::Added,
        old_path: None,
        new_path: Some(RepoPath::parse("new.txt")?),
        binary: false,
        hunks: Vec::new(),
    };
    let mut file_wire = wire;
    assert_eq!(
        append_file_fields(&mut file_wire, &file),
        Err(ReviewSourceError::BoundExceeded("bytes"))
    );
    let mut hunk_wire = Wire::new(DOMAIN.len())?;
    assert_eq!(
        append_hunk_fields(&mut hunk_wire, &hunk(Vec::new())),
        Err(ReviewSourceError::BoundExceeded("bytes"))
    );
    assert_eq!(
        canonical_bytes(
            &ReviewComparisonV1 {
                base: ReviewRevisionV1::WorkingTree,
                target: ReviewRevisionV1::WorkingTree,
            },
            &[],
            limits().max_bytes,
        ),
        Err(ReviewSourceError::InvalidMetadata("base"))
    );
    assert!(matches!(
        confine_repo_path(&root, &RepoPath::parse("missing.txt")?),
        Ok(())
    ));
    assert_eq!(
        finalize_pending(PendingFile {
            old: None,
            new: None,
            hint: PatchStatus::Modified,
            binary: false,
            hunks: Vec::new(),
        }),
        Err(ReviewSourceError::Parse("unresolved git path".to_owned()))
    );
    let mut parser = PatchParser {
        root: &root,
        limits: limits(),
        files: Vec::new(),
        pending: None,
        hunk: None,
        last_side: None,
        hunk_count: 0,
        line_count: 0,
    };
    assert_eq!(
        parser.line("unexpected"),
        Err(ReviewSourceError::Parse(
            "diff line outside file".to_owned()
        ))
    );
    assert_eq!(parser.start_file("invalid"), Ok(()));
    assert_eq!(
        parser.extended_header("unknown"),
        Err(ReviewSourceError::Parse("unknown git header".to_owned()))
    );
    assert_eq!(
        parser.body_row("invalid"),
        Err(ReviewSourceError::Parse("unexpected diff body".to_owned()))
    );
    assert_eq!(
        parser.no_newline_marker(),
        Err(ReviewSourceError::Parse(
            "newline marker without row".to_owned()
        ))
    );
    assert_eq!(
        parser.push_rows([TypedRow::Context("row".to_owned())]),
        Err(ReviewSourceError::Parse("row without hunk".to_owned()))
    );
    assert_eq!(parser.close_hunk(), Ok(()));
    assert!(matches!(
        append_untracked(
            b"missing-terminator",
            &root,
            &confined,
            limits(),
            Instant::now(),
            &CancellationToken::default(),
            &mut Vec::new(),
        ),
        Err(ReviewSourceError::Parse(_))
    ));
    assert!(matches!(
        synthesize_untracked(
            RepoPath::parse("missing.txt")?,
            &confined,
            limits(),
            Instant::now(),
            &CancellationToken::default(),
        ),
        Err(ReviewSourceError::Io(_))
    ));
    let mut child = spawn_shell("exit 7")?;
    assert_eq!(
        run_bounded(&mut child, limits(), &CancellationToken::default()),
        Err(ReviewSourceError::Process(String::new()))
    );
    let (sender, receiver) = mpsc::sync_channel(1);
    drop(sender);
    assert_eq!(drain_events(&receiver), Ok(()));
    let readers = [
        thread::spawn(|| std::panic::resume_unwind(Box::new("reader"))),
        thread::spawn(|| {}),
    ];
    assert_eq!(
        join_readers(readers),
        Err(ReviewSourceError::Process("reader panic".to_owned()))
    );
    Ok(())
}

#[test]
fn direct_negative_witnesses_for_adapter_operations() -> Result<(), ReviewSourceError> {
    let temp = TempRepo::new("direct-adapter")?;
    let root = temp.repo();
    fs::create_dir_all(&root)?;
    let workspace = WorkspaceId::new("direct-adapter")?;
    let git_program = test_git_program()?;
    let adapter = ShowcaseGitSourceAdapter::new(workspace, root.clone(), Some(&git_program))?;
    assert!(matches!(
        adapter.git(
            &["not-a-git-subcommand"],
            limits(),
            &CancellationToken::default(),
        ),
        Err(ReviewSourceError::Process(_))
    ));
    assert!(matches!(
        adapter.verify_root(limits(), &CancellationToken::default()),
        Err(ReviewSourceError::Process(_))
    ));
    assert!(matches!(
        adapter.object_format(limits(), &CancellationToken::default()),
        Err(ReviewSourceError::Process(_))
    ));
    assert!(matches!(
        adapter.resolve_base(40, limits(), &CancellationToken::default()),
        Err(ReviewSourceError::Process(_))
    ));
    let cancelled = CancellationToken::default();
    cancelled.cancel();
    assert_eq!(
        parse_patch_for_request(b"", &root, limits(), Instant::now(), &cancelled),
        Err(ReviewSourceError::Cancelled)
    );
    let mut parser = PatchParser {
        root: &root,
        limits: limits(),
        files: Vec::new(),
        pending: Some(PendingFile {
            old: None,
            new: None,
            hint: PatchStatus::Modified,
            binary: false,
            hunks: Vec::new(),
        }),
        hunk: None,
        last_side: None,
        hunk_count: 0,
        line_count: 0,
    };
    assert_eq!(
        parser.close_file(),
        Err(ReviewSourceError::Parse("unresolved git path".to_owned()))
    );
    let candidate = ReloadCandidate {
        invocation_id: InvocationId(2),
        expected_source_revision: 0,
        artifact: make_artifact(
            ReviewComparisonV1 {
                base: ReviewRevisionV1::GitObject("0".repeat(40)),
                target: ReviewRevisionV1::WorkingTree,
            },
            Vec::new(),
            1,
            limits(),
        )?,
    };
    assert_eq!(
        accept_reload(None, InvocationId(1), &candidate, limits()),
        Err(ReviewSourceError::StaleInvocation)
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn process_termination_treats_reaped_children_as_already_stopped() -> Result<(), ReviewSourceError>
{
    let mut terminated = spawn_shell("exit 0")?;
    terminated.wait()?;
    assert_eq!(terminate_child(&mut terminated), Ok(()));

    let mut reaped_group = spawn_shell("exit 0")?;
    reaped_group.wait()?;
    assert!(kill_process_group(&reaped_group).is_ok());
    Ok(())
}

pub fn unix_symlink_contract(fixture: &Fixture) -> Result<(), ReviewSourceError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        // An external symlink, cleaned by the same RAII guard as the repo.
        let external = fixture.repo.base.join("escape.link");
        let _ = fs::remove_file(&external);
        symlink("/tmp", &external)?;
        // An untracked symlink inside the repository must be rejected.
        let escape = fixture.repo.repo().join("escape");
        let _ = fs::remove_file(&escape);
        symlink("/tmp", &escape)?;
        assert!(matches!(
            fixture
                .adapter
                .load(&request(&fixture.workspace, limits(), 1, 2)),
            Err(ReviewSourceError::SymlinkRejected(_))
        ));
    }
    Ok(())
}
