use super::{
    AnchorSide, CanonicalHunkAnchor, IDENTITY, LineAnchor, PatchStatus, ReviewPresentation,
    SourceAnchor, TestResult, context, ensure, file, fixture_files, hunk, model, path,
    presentation_count, resolve_presentation,
};

// -- matrix sections ----------------------------------------------------

pub(super) fn presentation_boundaries() -> TestResult {
    let table = [
        (39, 12, ReviewPresentation::StatusOnly),
        (40, 11, ReviewPresentation::StatusOnly),
        (40, 12, ReviewPresentation::Compact),
        (79, 20, ReviewPresentation::Compact),
        (80, 19, ReviewPresentation::Compact),
        (80, 20, ReviewPresentation::Unified),
        (120, 30, ReviewPresentation::Unified),
        (180, 40, ReviewPresentation::Unified),
    ];
    for (width, height, expected) in table {
        let subject = model(width, height)?;
        ensure(
            resolve_presentation(width, height) == expected
                && subject.presentation() == expected
                && subject.terminal() == (width, height)
                && subject.visible(),
            &format!("presentation for {width}x{height}"),
        )?;
    }
    ensure(presentation_count() == 3, "exactly three presentations")?;
    Ok(())
}

pub(super) fn canonical_anchor_contract() -> TestResult {
    let files = fixture_files()?;
    let core = path("src/lib/core.rs")?;
    let line = LineAnchor::build(IDENTITY, &core, AnchorSide::Old, 11)?;
    ensure(
        line.spelling()
            == "prs1:l:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef:src%2Flib%2Fcore.rs:old:11",
        "line anchor canonical spelling",
    )?;
    ensure(
        LineAnchor::parse(line.spelling())? == line,
        "line anchor input-byte round trip",
    )?;
    ensure(line.validate(&files).is_ok(), "valid old-side line anchor")?;
    ensure(
        line.side() == AnchorSide::Old && line.line() == 11,
        "parsed line fields retain side and line",
    )?;
    ensure(
        SourceAnchor::Line(line.clone()).spelling() == line.spelling(),
        "line source-anchor variant preserves canonical spelling",
    )?;
    let new_side = LineAnchor::build(IDENTITY, &core, AnchorSide::New, 11)?;
    ensure(
        new_side.validate(&files).is_ok(),
        "valid new-side line anchor",
    )?;
    let hunk = CanonicalHunkAnchor::build(IDENTITY, &core, 10, 2, 10, 2)?;
    ensure(
        CanonicalHunkAnchor::parse(hunk.spelling())? == hunk,
        "hunk anchor round trip",
    )?;
    ensure(
        hunk.validate(&files).is_ok(),
        "hunk anchor exact coordinates",
    )?;
    let renamed_new = CanonicalHunkAnchor::build(IDENTITY, &path("src/new_name.rs")?, 1, 1, 1, 1)?;
    let renamed_old = CanonicalHunkAnchor::build(IDENTITY, &path("src/old_name.rs")?, 1, 1, 1, 1)?;
    ensure(
        renamed_new.validate(&files).is_ok() && renamed_old.validate(&files).is_err(),
        "renamed hunk has only the new display-path spelling",
    )?;
    let spaced = path("docs/weird name é.md")?;
    let encoded = LineAnchor::build(IDENTITY, &spaced, AnchorSide::Old, 4)?;
    ensure(
        LineAnchor::parse(encoded.spelling())? == encoded,
        "non-ASCII path round trip",
    )?;
    ensure(
        encoded.spelling().contains("%20") && encoded.spelling().contains("%C3%A9"),
        "space and non-ASCII percent-encoded uppercase",
    )?;
    Ok(())
}

pub(super) fn anchor_negatives() -> TestResult {
    let core = path("src/lib/core.rs")?;
    // Alternate escapes: lowercase hexadecimal after `%`.
    let lower = format!("prs1:l:{IDENTITY}:src%2flib%2Fcore.rs:old:11");
    ensure(
        LineAnchor::parse(&lower).is_err(),
        "lowercase escape rejected",
    )?;
    // Encoded unreserved byte.
    let unreserved = format!("prs1:l:{IDENTITY}:src%2Flib%2Fcore%2Ers:old:11");
    ensure(
        LineAnchor::parse(&unreserved).is_err(),
        "encoded unreserved rejected",
    )?;
    // Literal reserved byte that must be encoded.
    let literal = format!("prs1:l:{IDENTITY}:src/lib/core.rs:old:11");
    ensure(
        LineAnchor::parse(&literal).is_err(),
        "unencoded reserved byte rejected",
    )?;
    // Dot segments in the decoded path.
    let dots = format!("prs1:l:{IDENTITY}:a%2F.%2Fb:old:11");
    ensure(LineAnchor::parse(&dots).is_err(), "dot segment rejected")?;
    let parent = format!("prs1:l:{IDENTITY}:a%2F..%2Fb:old:11");
    ensure(
        LineAnchor::parse(&parent).is_err(),
        "parent segment rejected",
    )?;
    for bad_hunk in [
        format!("prs1:h:{IDENTITY}:src%2flib%2Fcore.rs:10:2:10:2"),
        format!("prs1:h:{IDENTITY}:src%2Flib%2Fcore%2Ers:10:2:10:2"),
        format!("prs1:h:{IDENTITY}:src%2Flib%2Fcore.rs:010:2:10:2"),
    ] {
        ensure(
            CanonicalHunkAnchor::parse(&bad_hunk).is_err(),
            "non-canonical hunk spelling rejected",
        )?;
    }
    // Malformed artifact identities.
    for bad in [
        &IDENTITY[..63],
        "ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef01234567",
        "g123456789abcdef0123456789abcdef0123456789abcdef0123456789abcde",
    ] {
        let malformed = format!("prs1:l:{bad}:src%2Fcore.rs:old:11");
        ensure(
            LineAnchor::parse(&malformed).is_err(),
            "malformed artifact identity rejected",
        )?;
    }
    // Line zero and leading zeros.
    ensure(
        LineAnchor::build(IDENTITY, &core, AnchorSide::Old, 0).is_err(),
        "line zero rejected on build",
    )?;
    let zero = format!("prs1:l:{IDENTITY}:src%2Fcore.rs:old:0");
    ensure(LineAnchor::parse(&zero).is_err(), "line zero rejected")?;
    let leading = format!("prs1:l:{IDENTITY}:src%2Fcore.rs:old:011");
    ensure(
        LineAnchor::parse(&leading).is_err(),
        "leading zero rejected",
    )?;
    // Side words outside the canonical two.
    for word in ["base", "target", "OLD", "New"] {
        let bad_side = format!("prs1:l:{IDENTITY}:src%2Fcore.rs:{word}:11");
        ensure(
            LineAnchor::parse(&bad_side).is_err(),
            "non-canonical side word",
        )?;
    }
    // Orientation swap: the added file has no base side, the deleted file
    // has no target side.
    let files = fixture_files()?;
    let added = path("docs/new-guide.md")?;
    let deleted = path("old/legacy.txt")?;
    ensure(
        LineAnchor::build(IDENTITY, &added, AnchorSide::Old, 1)
            .and_then(|anchor| anchor.validate(&files))
            .is_err(),
        "old side on added file rejected",
    )?;
    ensure(
        LineAnchor::build(IDENTITY, &deleted, AnchorSide::New, 3)
            .and_then(|anchor| anchor.validate(&files))
            .is_err(),
        "new side on deleted file rejected",
    )?;
    // Line outside every hunk extent on the side.
    let outside = LineAnchor::build(IDENTITY, &core, AnchorSide::Old, 99)?;
    ensure(
        outside.validate(&files).is_err(),
        "line outside extent rejected",
    )?;
    let mismatched = vec![file(
        PatchStatus::Modified,
        Some("mismatch.txt"),
        Some("mismatch.txt"),
        false,
        vec![hunk(1, 5, 1, 1, vec![context("only")])],
    )?];
    let declared_only = LineAnchor::build(IDENTITY, &path("mismatch.txt")?, AnchorSide::Old, 3)?;
    ensure(
        declared_only.validate(&mismatched).is_err(),
        "declared count cannot create a line without a typed row",
    )?;
    // Swapped and invented hunk coordinates.
    let swapped = CanonicalHunkAnchor::build(IDENTITY, &core, 2, 10, 2, 10)?;
    ensure(
        swapped.validate(&files).is_err(),
        "swapped hunk coordinates rejected",
    )?;
    ensure(
        CanonicalHunkAnchor::build(IDENTITY, &core, 1, 1, 1, 1)
            .and_then(|anchor| anchor.validate(&files))
            .is_err(),
        "invented hunk coordinates rejected",
    )?;
    Ok(())
}
