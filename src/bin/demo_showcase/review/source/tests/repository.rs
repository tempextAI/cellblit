use super::*;

pub fn repository_authority_contract(fixture: &Fixture) -> Result<(), ReviewSourceError> {
    let root = fixture.repo.repo();
    repository_root_spelling_contract(fixture, &root)?;
    repository_git_environment_contract(fixture, &root)?;
    repository_identity_contract(fixture)?;
    Ok(())
}

pub fn repository_root_spelling_contract(
    fixture: &Fixture,
    root: &Path,
) -> Result<(), ReviewSourceError> {
    assert!(matches!(
        ShowcaseGitSourceAdapter::new(
            fixture.workspace.clone(),
            PathBuf::from("relative"),
            Some(&fixture.adapter.git_program),
        ),
        Err(ReviewSourceError::NonCanonicalRoot(_))
    ));
    let mut trailing = root.as_os_str().to_owned();
    trailing.push("/");
    assert!(matches!(
        ShowcaseGitSourceAdapter::new(
            fixture.workspace.clone(),
            PathBuf::from(trailing),
            Some(&fixture.adapter.git_program),
        ),
        Err(ReviewSourceError::NonCanonicalRoot(_))
    ));
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let link = fixture.repo.base.join("root.link");
        let _ = fs::remove_file(&link);
        symlink(root, &link)?;
        assert!(matches!(
            ShowcaseGitSourceAdapter::new(
                fixture.workspace.clone(),
                link,
                Some(&fixture.adapter.git_program),
            ),
            Err(ReviewSourceError::SymlinkRejected(_))
        ));
    }
    let subdirectory = root.join("authority-sub");
    fs::create_dir_all(&subdirectory)?;
    let sub_adapter = ShowcaseGitSourceAdapter::new(
        fixture.workspace.clone(),
        subdirectory.clone(),
        Some(&fixture.adapter.git_program),
    )?;
    assert!(matches!(
        sub_adapter.load(&request(&fixture.workspace, limits(), 1, 2)),
        Err(ReviewSourceError::NonCanonicalRoot(_))
    ));
    fs::remove_dir(&subdirectory)?;
    Ok(())
}

pub fn repository_git_environment_contract(
    fixture: &Fixture,
    root: &Path,
) -> Result<(), ReviewSourceError> {
    assert!(matches!(
        ShowcaseGitSourceAdapter::new(
            fixture.workspace.clone(),
            root.to_path_buf(),
            Some(Path::new("git")),
        ),
        Err(ReviewSourceError::InvalidMetadata("git executable path"))
    ));
    assert!(
        CHILD_ENV_ALLOWLIST
            .iter()
            .all(|name| !name.starts_with("GIT_")),
        "the inherited allowlist must never carry Git authority"
    );
    assert_eq!(
        &GIT_GLOBAL_ARGS[..3],
        ["--no-replace-objects", "--no-pager", "--no-optional-locks"]
    );
    assert!(GIT_ENV_OVERRIDES.contains(&("GIT_CONFIG_NOSYSTEM", "1")));
    assert!(GIT_ENV_OVERRIDES.contains(&("GIT_CONFIG_GLOBAL", "/dev/null")));
    assert!(GIT_ENV_OVERRIDES.contains(&("GIT_ATTR_NOSYSTEM", "1")));
    assert!(GIT_ENV_OVERRIDES.contains(&("GIT_OPTIONAL_LOCKS", "0")));
    assert!(GIT_ENV_OVERRIDES.contains(&("LC_ALL", "C")));
    assert!(GIT_ENV_OVERRIDES.contains(&("GIT_PAGER", "cat")));
    assert!(
        GIT_GLOBAL_ARGS
            .windows(2)
            .any(|pair| pair == ["-c", "core.fsmonitor=false"])
    );

    // Behavioral proof: hostile inherited values set before sanitation
    // cannot influence the sanitized command.
    let trace_path = root.join("hostile-git-trace");
    let _ = fs::remove_file(&trace_path);
    assert!(fixture.adapter.git_program.is_absolute());
    assert_eq!(
        fixture.adapter.git_program,
        fixture.adapter.git_program.canonicalize()?
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let hostile_directory = root.join("hostile-path");
        let hostile_git = hostile_directory.join("git");
        let hostile_trace = hostile_directory.join("hostile-path-git-ran");
        let probe_home = root.join("hostile-probe-home");
        fs::create_dir_all(&hostile_directory)?;
        fs::create_dir_all(&probe_home)?;
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' ran >> '{}'\nexit 99\n",
            shell_single_quote(&hostile_trace.to_string_lossy())
        );
        fs::write(&hostile_git, script.as_bytes())?;
        fs::set_permissions(&hostile_git, fs::Permissions::from_mode(0o755))?;
        // The probe is this module's own test; build its libtest path from
        // the module path so it follows the test when the module moves. The
        // "running 1 test" check below fails if the name selects nothing.
        let probe_test = {
            let module = module_path!();
            let module = module.split_once("::").map_or(module, |(_, rest)| rest);
            format!("{module}::hostile_path_child_probe")
        };
        let probe_output = Command::new(std::env::current_exe()?)
            .args([
                probe_test.as_str(),
                "--exact",
                "--test-threads=1",
                "--nocapture",
            ])
            .env_clear()
            .env("PATH", &hostile_directory)
            .env("HOME", &probe_home)
            .env("REVIEW_HOSTILE_PROBE_DIR", &hostile_directory)
            .output()?;
        assert!(
            probe_output.status.success(),
            "the re-exec probe must resolve and run trusted Git: {}",
            String::from_utf8_lossy(&probe_output.stderr)
        );
        assert!(
            String::from_utf8_lossy(&probe_output.stdout).contains("running 1 test"),
            "the re-exec probe must select exactly one test"
        );
        assert!(
            !hostile_trace.exists(),
            "the re-exec resolver probe must not run hostile Git"
        );
        let direct_output = Command::new("git")
            .args(["rev-parse", "--show-toplevel"])
            .env_clear()
            .env("PATH", &hostile_directory)
            .env("REVIEW_HOSTILE_PROBE_DIR", &hostile_directory)
            .output()?;
        assert!(!direct_output.status.success());
        assert!(
            hostile_trace.exists(),
            "the positive control must prove the hostile Git is runnable"
        );
        fs::remove_file(&hostile_trace)?;
        fs::remove_file(&hostile_git)?;
        fs::remove_dir(&probe_home)?;
        fs::remove_dir(&hostile_directory)?;
    }
    let mut command = Command::new(&fixture.adapter.git_program);
    command
        .current_dir(root)
        .args(["rev-parse", "--show-toplevel"])
        .env("GIT_DIR", "/nonexistent-prs-v1")
        .env("GIT_WORK_TREE", "/nonexistent-prs-v1")
        .env("GIT_INDEX_FILE", "/nonexistent-prs-v1")
        .env("GIT_OBJECT_DIRECTORY", "/nonexistent-prs-v1")
        .env("GIT_CONFIG_COUNT", "9")
        .env("GIT_PREFIX", "/nonexistent-prs-v1")
        .env("GIT_NAMESPACE", "hostile")
        .env("GIT_CEILING_DIRECTORIES", "/nonexistent-prs-v1")
        .env("GIT_DIFF_OPTS", "--unified=0")
        .env("GIT_TRACE", &trace_path)
        .env("GIT_TRACE2_EVENT", &trace_path);
    sanitize_git_env(&mut command);
    let output = command.output()?;
    assert!(output.status.success());
    let toplevel = git_output_path(&output.stdout)?.canonicalize()?;
    assert_eq!(toplevel, root.canonicalize()?);
    assert!(
        !trace_path.exists(),
        "Git trace variables must not create repository files"
    );

    // Repository-local fsmonitor configuration is executable authority.
    // Prove the fixture hook runs under ordinary Git, then prove the
    // adapter's command-line override suppresses it.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let fsmonitor = root.join("hostile-fsmonitor.sh");
        let fsmonitor_trace = root.join("hostile-fsmonitor-ran");
        fs::write(
            &fsmonitor,
            b"#!/bin/sh\n: >\"${0%/*}/hostile-fsmonitor-ran\"\nexit 0\n",
        )?;
        fs::set_permissions(&fsmonitor, fs::Permissions::from_mode(0o755))?;
        let fsmonitor_value = fsmonitor.to_string_lossy().into_owned();
        git(root, &["config", "core.fsmonitor", &fsmonitor_value])?;
        git(root, &["status", "--porcelain"])?;
        assert!(
            fsmonitor_trace.exists(),
            "negative control must prove repository-local fsmonitor executes"
        );
        fs::remove_file(&fsmonitor_trace)?;
        fixture
            .adapter
            .load(&request(&fixture.workspace, limits(), 1, 41))?;
        assert!(
            !fsmonitor_trace.exists(),
            "sanitized source loading must disable repository-local fsmonitor"
        );
        git(root, &["config", "--unset", "core.fsmonitor"])?;
        fs::remove_file(&fsmonitor)?;
    }
    Ok(())
}

#[test]
fn hostile_path_child_probe() -> Result<(), ReviewSourceError> {
    let Some(probe_directory) = std::env::var_os("REVIEW_HOSTILE_PROBE_DIR") else {
        eprintln!(
            "GATE-SKIP:hostile_path_child_probe:requires REVIEW_HOSTILE_PROBE_DIR from parent re-exec test"
        );
        return Ok(());
    };
    let probe_directory = PathBuf::from(probe_directory);
    let marker = probe_directory.join("hostile-path-git-ran");
    let temp = TempRepo::new("hostile-path-child")?;
    let root = temp.repo();
    let trusted_git = fixed_test_git_program()?;
    init_repo_with_program(&root, &[], &trusted_git)?;
    write(&root, "base.txt", b"base\n")?;
    git_with_program(&root, &["add", "."], &trusted_git)?;
    git_with_program(&root, &["commit", "-m", "initial"], &trusted_git)?;
    let workspace = WorkspaceId::new("hostile-path-child")?;
    let construction =
        ShowcaseGitSourceAdapter::new_without_git_candidates(workspace.clone(), root);
    match construction {
        Err(ReviewSourceError::InvalidMetadata("git executable")) => {}
        Ok(adapter) => {
            let _ = adapter.load(&request(&workspace, limits(), 0, 1));
            if marker.exists() {
                return Err(ReviewSourceError::Process(
                    "hostile PATH Git executable ran".to_owned(),
                ));
            }
            return Err(ReviewSourceError::Process(
                "empty trusted Git candidates unexpectedly constructed".to_owned(),
            ));
        }
        Err(error) => return Err(error),
    }
    if marker.exists() {
        return Err(ReviewSourceError::Process(
            "hostile PATH Git executable ran".to_owned(),
        ));
    }
    Ok(())
}

pub fn repository_identity_contract(fixture: &Fixture) -> Result<(), ReviewSourceError> {
    let spaced_root = fixture.repo.base.join(" repo with edge spaces ");
    init_repo(&spaced_root, &[])?;
    write(&spaced_root, "base.txt", b"base\n")?;
    git(&spaced_root, &["add", "."])?;
    git(&spaced_root, &["commit", "-m", "spaced root"])?;
    let spaced_workspace = WorkspaceId::new("spaced-root")?;
    let spaced_adapter = ShowcaseGitSourceAdapter::new(
        spaced_workspace.clone(),
        spaced_root.canonicalize()?,
        Some(&fixture.adapter.git_program),
    )?;
    assert!(
        spaced_adapter
            .load(&request(&spaced_workspace, limits(), 0, 1))?
            .artifact()
            .files()
            .is_empty(),
        "root verification must preserve leading and trailing spaces"
    );

    assert_eq!(object_hex_len("sha1"), Ok(40));
    assert_eq!(object_hex_len("sha256"), Ok(64));
    assert_eq!(
        object_hex_len("sha3"),
        Err(ReviewSourceError::UnsupportedObjectFormat(
            "sha3".to_owned()
        ))
    );
    assert_eq!(
        validate_object_id(&"a".repeat(39), 40),
        Err(ReviewSourceError::InvalidMetadata("object identity"))
    );
    assert_eq!(
        validate_object_id(&"A".repeat(40), 40),
        Err(ReviewSourceError::InvalidMetadata("object identity"))
    );
    assert_eq!(validate_object_id(&"0".repeat(64), 64), Ok(()));
    Ok(())
}

pub fn root_replacement_contract() -> Result<(), ReviewSourceError> {
    let temp = TempRepo::new("root-replacement")?;
    let root = temp.repo();
    init_repo(&root, &[])?;
    write(&root, "original.txt", b"original\n")?;
    git(&root, &["add", "."])?;
    git(&root, &["commit", "-m", "original"])?;
    let workspace = WorkspaceId::new("root-replacement")?;
    let git_program = test_git_program()?;
    let adapter =
        ShowcaseGitSourceAdapter::new(workspace.clone(), root.clone(), Some(&git_program))?;

    let moved = temp.base.join("moved-repo");
    fs::rename(&root, &moved)?;
    init_repo(&root, &[])?;
    write(&root, "replacement.txt", b"replacement\n")?;
    git(&root, &["add", "."])?;
    git(&root, &["commit", "-m", "replacement"])?;

    assert!(matches!(
        adapter.load(&request(&workspace, limits(), 0, 1)),
        Err(ReviewSourceError::NonCanonicalRoot(path)) if path == moved
    ));
    Ok(())
}

/// A commit landing after base resolution cannot move the candidate base:
/// the diff still runs from the previously resolved object to the current
/// working tree.
pub fn head_movement_seam_contract() -> Result<(), ReviewSourceError> {
    let temp = TempRepo::new("seam")?;
    let root = temp.repo();
    init_repo(&root, &[])?;
    write(&root, "base.txt", b"base\n")?;
    git(&root, &["add", "."])?;
    git(&root, &["commit", "-m", "initial"])?;
    let workspace = WorkspaceId::new("seam")?;
    let git_program = test_git_program()?;
    let adapter =
        ShowcaseGitSourceAdapter::new(workspace.clone(), root.clone(), Some(&git_program))?;
    let hook_root = root.clone();
    adapter.set_post_head_resolution(Box::new(move || {
        write(&hook_root, "seam.txt", b"seam\n")?;
        git(&hook_root, &["add", "seam.txt"])?;
        git(&hook_root, &["commit", "-m", "seam"])?;
        Ok(())
    }))?;
    let before = rev_parse_head(&root)?;
    let candidate = adapter.load(&request(&workspace, limits(), 0, 1))?;
    let after = rev_parse_head(&root)?;
    assert_ne!(before, after, "the hook must land a commit mid-load");
    assert_eq!(
        candidate.artifact().comparison().base,
        ReviewRevisionV1::GitObject(before)
    );
    let files = candidate.artifact().files();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].status, PatchStatus::Added);
    assert_eq!(
        files[0].new_path.as_ref().map(RepoPath::as_str),
        Some("seam.txt")
    );
    assert_eq!(rows_of(&files[0]), &[TypedRow::Addition("seam".to_owned())]);
    Ok(())
}

pub fn sha256_repository_contract() -> Result<(), ReviewSourceError> {
    let temp = TempRepo::new("sha256")?;
    let root = temp.repo();
    init_repo(&root, &["--object-format=sha256"])?;
    write(&root, "sha.txt", b"sha\n")?;
    git(&root, &["add", "."])?;
    git(&root, &["commit", "-m", "initial"])?;
    let workspace = WorkspaceId::new("sha256")?;
    let git_program = test_git_program()?;
    let adapter = ShowcaseGitSourceAdapter::new(workspace.clone(), root, Some(&git_program))?;
    let candidate = adapter.load(&request(&workspace, limits(), 0, 1))?;
    let base = match &candidate.artifact().comparison().base {
        ReviewRevisionV1::GitObject(value) => value.clone(),
        ReviewRevisionV1::WorkingTree => {
            return Err(ReviewSourceError::InvalidMetadata("base"));
        }
    };
    assert_eq!(base.len(), 64);
    assert_eq!(base, base.to_ascii_lowercase());
    assert_eq!(candidate.artifact().artifact_sha256_hex().len(), 64);
    assert_eq!(candidate.artifact().files().len(), 0);
    Ok(())
}
