use super::*;

fn list_examples() -> Vec<String> {
    let mut names = Vec::new();
    let entries = fs::read_dir("examples").expect("read examples dir");

    for entry in entries {
        let entry = entry.expect("read dir entry");
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        names.push(stem.to_string());
    }

    names.sort();
    names
}

use std::sync::OnceLock;

static ALL_SURFACES_BUILT: OnceLock<Result<(), String>> = OnceLock::new();

fn run_cargo(args: &[&str]) -> std::process::Output {
    Command::new("cargo")
        .args(args)
        .output()
        .expect("failed to execute cargo")
}

fn ensure_all_surfaces_built() {
    let result = ALL_SURFACES_BUILT.get_or_init(|| {
        let jobs = std::env::var("OPENTUI_EXAMPLE_BUILD_JOBS").ok();
        let output = if cfg!(unix) {
            let mut args = vec!["build", "--all-features", "--examples", "--bins"];
            if let Some(ref jobs) = jobs {
                args.push("-j");
                args.push(jobs);
            }
            run_cargo(&args)
        } else {
            let mut args = vec!["build", "--all-features", "--bins"];
            if let Some(ref jobs) = jobs {
                args.push("-j");
                args.push(jobs);
            }
            for surface in IMPORTED_EXAMPLE_SURFACES
                .iter()
                .filter(|surface| builds_on_this_target(surface.stem))
            {
                args.push("--example");
                args.push(surface.stem);
            }
            run_cargo(&args)
        };
        if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).into_owned())
        }
    });
    if let Err(stderr) = result {
        panic!("building all examples and binaries failed:\n{stderr}");
    }
}

fn target_debug_dir() -> std::path::PathBuf {
    let target_dir = std::env::var_os("CARGO_TARGET_DIR").map_or_else(
        || std::path::PathBuf::from("target"),
        std::path::PathBuf::from,
    );
    target_dir.join("debug")
}

fn example_binary_path(stem: &str) -> std::path::PathBuf {
    target_debug_dir()
        .join("examples")
        .join(format!("{stem}{}", std::env::consts::EXE_SUFFIX))
}

fn bin_binary_path(stem: &str) -> std::path::PathBuf {
    target_debug_dir().join(format!("{stem}{}", std::env::consts::EXE_SUFFIX))
}

fn compile_example(name: &str) {
    ensure_all_surfaces_built();
    let binary = example_binary_path(name);
    assert!(
        binary.is_file(),
        "example `{name}` binary was not produced at {}",
        binary.display()
    );
}

#[test]
fn demo_surface_matrix_matches_examples_dir() {
    let examples = list_examples();
    let mut documented: Vec<String> = IMPORTED_EXAMPLE_SURFACES
        .iter()
        .map(|surface| surface.stem.to_string())
        .collect();
    documented.sort();

    assert_eq!(
        documented, examples,
        "Every imported example must have an explicit coverage tier"
    );

    for surface in IMPORTED_EXAMPLE_SURFACES {
        assert!(
            !surface.reason.is_empty(),
            "coverage reason for {} should not be empty",
            surface.stem
        );
    }
}

/// The launcher calls itself a list of all Genesis example demos, so its list
/// is checked against the directory: every example is listed except the
/// launcher itself and the PTY fixture, which is not a demo. The README's
/// stated count is checked the same way. Both used to drift by hand
///.
#[test]
fn launcher_and_readme_agree_with_the_examples_dir() {
    let examples = list_examples();
    let excluded: &[(&str, &str)] = &[
        ("00_launcher", "the launcher does not list itself"),
        (
            "acceptance_engine",
            "application adapter process; launched through the acceptance runner",
        ),
        (
            "terminal_restore_probe",
            "PTY fixture for terminal_restore_pty, not a demo",
        ),
    ];
    for (stem, _) in excluded {
        assert!(
            examples.iter().any(|e| e == stem),
            "excluded stem {stem} no longer exists; drop it from the exclusion list"
        );
    }

    let source = fs::read_to_string("examples/00_launcher.rs").expect("read launcher source");
    let mut listed: Vec<String> = examples
        .iter()
        .filter(|stem| source.contains(&format!("\"{stem}\"")))
        .cloned()
        .collect();
    listed.sort();
    let mut expected: Vec<String> = examples
        .iter()
        .filter(|stem| !excluded.iter().any(|(x, _)| x == stem))
        .cloned()
        .collect();
    expected.sort();
    assert_eq!(
        listed, expected,
        "examples/00_launcher.rs must list every example except: {excluded:?}"
    );

    let readme = fs::read_to_string("README.md").expect("read README");
    let claim = format!("**{} examples**", examples.len());
    assert!(
        readme.contains(&claim),
        "README.md must state the current example count: {claim}"
    );
}

/// Examples that need a Unix-only module (`termctrl` is compiled only for
/// Unix, `src/lib.rs`), so the sweeps below skip them on other targets.
const UNIX_ONLY_EXAMPLES: &[&str] = &["80_semantic_snapshot"];

/// Whether `stem` can build on the target running these tests.
fn builds_on_this_target(stem: &str) -> bool {
    cfg!(unix) || !UNIX_ONLY_EXAMPLES.contains(&stem)
}

#[test]
fn examples_compile() {
    let mut failures = Vec::new();
    let cube_source =
        fs::read_to_string("examples/70_draggable_cube.rs").expect("read draggable cube source");
    assert!(
        cube_source.contains("self.yaw += dx as f64 * DRAG_YAW;")
            && cube_source.contains("self.pitch += dy as f64 * DRAG_PITCH;")
            && !cube_source.contains("(dx as f64).mul_add(DRAG_YAW, self.yaw)")
            && !cube_source.contains("(dy as f64).mul_add(DRAG_PITCH, self.pitch)"),
        "draggable cube must preserve non-fused drag accumulation"
    );

    ensure_all_surfaces_built();
    for surface in IMPORTED_EXAMPLE_SURFACES
        .iter()
        .filter(|surface| builds_on_this_target(surface.stem))
    {
        if !example_binary_path(surface.stem).is_file() {
            failures.push(surface.stem);
        }
    }

    assert!(
        failures.is_empty(),
        "Examples failed to compile: {failures:?}"
    );
}

#[test]
fn compile_only_examples_are_preserved() {
    let mut checked = 0usize;
    for surface in IMPORTED_EXAMPLE_SURFACES
        .iter()
        .filter(|surface| surface.tier == SurfaceTier::CompileOnly)
    {
        compile_example(surface.stem);
        checked += 1;
    }
    assert!(
        checked > 0,
        "at least one CompileOnly example surface must be preserved"
    );
}

#[test]
fn interactive_examples_remain_documented_and_buildable() {
    assert!(
        !IMPORTED_EXAMPLE_SURFACES.is_empty(),
        "imported example surface table must not be empty"
    );
    let expected = IMPORTED_EXAMPLE_SURFACES
        .iter()
        .filter(|surface| surface.tier == SurfaceTier::InteractiveDocumented)
        .count();
    let mut checked = 0usize;
    for surface in IMPORTED_EXAMPLE_SURFACES
        .iter()
        .filter(|surface| surface.tier == SurfaceTier::InteractiveDocumented)
    {
        assert!(
            surface.reason.contains("interactive"),
            "interactive-only tier should explain why default automation is not yet truthful"
        );
        compile_example(surface.stem);
        checked += 1;
    }
    assert_eq!(
        checked, expected,
        "every InteractiveDocumented example surface must be checked"
    );
}

#[test]
fn feature_gated_examples_name_their_feature_and_still_build() {
    // A feature-gated example is the easiest kind to let rot: the default
    // sweep never builds it, exactly like the fuzz crate that sat broken
    // through a whole rename. Building it here with every feature on is what
    // stops that, and naming the feature is what stops a reader guessing.
    let mut checked = 0usize;
    for surface in IMPORTED_EXAMPLE_SURFACES
        .iter()
        .filter(|surface| surface.tier == SurfaceTier::FeatureGated)
    {
        assert!(
            surface.reason.contains("feature"),
            "feature-gated tier must name the feature the example needs: {}",
            surface.stem
        );
        if builds_on_this_target(surface.stem) {
            compile_example(surface.stem);
        }
        checked += 1;
    }
    assert!(
        checked > 0,
        "expected at least one FeatureGated example surface"
    );
}

#[test]
fn hello_example_runs() {
    if !Path::new("examples/hello.rs").exists() {
        eprintln!("GATE-SKIP:hello_example_runs:examples/hello.rs not present");
        return;
    }

    compile_example("hello");

    let output = Command::new(example_binary_path("hello"))
        .output()
        .expect("failed to execute hello example binary");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "hello example failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.contains("Buffer created"),
        "hello example output missing expected text"
    );
}

#[test]
fn headless_surfaces_exit_successfully() {
    const TIMEOUT: Duration = Duration::from_secs(30);

    let mut failures = Vec::new();
    let imported = IMPORTED_EXAMPLE_SURFACES
        .iter()
        .filter(|surface| surface.tier == SurfaceTier::Headless || surface.stem == "83_surface")
        .map(|surface| (surface.stem, "example"));
    let binaries = BINARY_SURFACES
        .iter()
        .filter(|surface| surface.tier == SurfaceTier::Headless)
        .map(|surface| (surface.stem, "binary"));

    // Build every surface once so the run timeout measures execution alone.
    ensure_all_surfaces_built();

    for (name, target) in imported.chain(binaries) {
        let binary = if target == "example" {
            example_binary_path(name)
        } else {
            bin_binary_path(name)
        };
        let mut child = Command::new(&binary)
            .arg("--headless")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap_or_else(|err| {
                panic!(
                    "run headless surface {} ({}): {err}",
                    name,
                    binary.display()
                )
            });
        let deadline = Instant::now() + TIMEOUT;

        loop {
            match child.try_wait().expect("wait for headless surface") {
                Some(status) if status.success() => break,
                Some(status) => {
                    failures.push(format!("{name}: exited with {status}"));
                    break;
                }
                None if Instant::now() >= deadline => {
                    child.kill().expect("stop timed out headless surface");
                    child.wait().expect("reap timed out headless surface");
                    failures.push(format!("{name}: exceeded {TIMEOUT:?}"));
                    break;
                }
                None => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    }

    assert!(
        failures.is_empty(),
        "Headless surfaces failed:\n{}",
        failures.join("\n")
    );
}

#[test]
fn demo_showcase_compiles() {
    assert!(
        Path::new("src/bin/demo_showcase.rs").exists(),
        "demo_showcase.rs not found - binary target missing"
    );

    ensure_all_surfaces_built();
    let binary = bin_binary_path("demo_showcase");
    assert!(
        binary.is_file(),
        "demo_showcase binary was not produced at {}\n\n\
         This is a critical failure - the demo is a flagship deliverable.",
        binary.display()
    );
}

/// The source text of the showcase binary: its root file and the modules
/// split out of it, in path order. The review screen is left out: it has
/// always had its own files and was never part of this text.
fn demo_showcase_source() -> std::io::Result<String> {
    let mut files = vec![std::path::PathBuf::from("src/bin/demo_showcase.rs")];
    for entry in fs::read_dir("src/bin/demo_showcase")? {
        let path = entry?.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name == "review") {
                continue;
            }
            for nested in fs::read_dir(&path)? {
                files.push(nested?.path());
            }
        } else {
            files.push(path);
        }
    }
    files.retain(|path| path.extension().is_some_and(|extension| extension == "rs"));
    files.sort();
    let mut source = String::new();
    for path in files {
        source.push_str(&fs::read_to_string(path)?);
        source.push('\n');
    }
    Ok(source)
}

#[test]
fn demo_showcase_links_do_not_expose_personal_repository_metadata() -> std::io::Result<()> {
    let source = demo_showcase_source()?;
    let company_site = "https://tempext.com/";

    assert!(
        source.matches(company_site).count() >= 4,
        "showcase product links must target {company_site}"
    );
    assert!(
        source
            .match_indices("github.com/")
            .all(|(index, _)| source[index..].starts_with("github.com/anomalyco/opentui")),
        "showcase source-host links must be limited to approved organizational provenance"
    );
    assert!(source.contains("authors = [\"Tempext Corporation\"]"));

    Ok(())
}

#[test]
fn demo_showcase_names_the_current_tour_length() -> std::io::Result<()> {
    let source = demo_showcase_source()?;

    assert!(
        source.contains("canonical tour script - 19 steps")
            && source.contains("Starting guided tour (19 steps)"),
        "showcase tour documentation and visible log must match the 19-step TOUR_SCRIPT"
    );

    Ok(())
}

#[test]
fn binary_surface_tiers_are_named() {
    assert!(BINARY_SURFACES.iter().any(|surface| {
        surface.stem == "demo_showcase" && surface.tier == SurfaceTier::Headless
    }));
    assert!(BINARY_SURFACES.iter().any(|surface| {
        surface.stem == "demo_showcase_snapshots" && surface.tier == SurfaceTier::Snapshot
    }));
    assert!(
        BINARY_SURFACES
            .iter()
            .any(|surface| { surface.stem == "demo_wow" && surface.tier == SurfaceTier::Headless })
    );
}

#[test]
fn demo_wow_compiles() {
    assert!(
        Path::new("src/bin/demo_wow.rs").exists(),
        "demo_wow.rs not found - binary target missing"
    );

    ensure_all_surfaces_built();
    let binary = bin_binary_path("demo_wow");
    assert!(
        binary.is_file(),
        "demo_wow binary was not produced at {}",
        binary.display()
    );
}
