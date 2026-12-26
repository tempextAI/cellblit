use super::*;

pub(super) fn status() -> StatusHeader {
    StatusHeader {
        base: "base".to_owned(),
        target: "target".to_owned(),
        artifact: "a".repeat(64),
        changed_files: 2,
        decisions: 1,
    }
}

pub(super) fn short_status() -> StatusHeader {
    StatusHeader {
        base: "b".to_owned(),
        target: "t".to_owned(),
        artifact: "a".to_owned(),
        changed_files: 1,
        decisions: 0,
    }
}

pub(super) fn grid(buffer: &OptimizedBuffer, region: Rect) -> String {
    let mut output = String::new();
    for y in region.y..region.y.saturating_add(region.height) {
        if y > region.y {
            output.push('\n');
        }
        for x in region.x..region.x.saturating_add(region.width) {
            let marker = buffer.get(x, y).map_or('?', |cell| match cell.content {
                CellContent::Char(value) => value,
                CellContent::Grapheme(_) => '¤',
                CellContent::Continuation => '~',
                CellContent::Empty => ' ',
            });
            output.push(marker);
        }
    }
    output
}

pub(super) fn buffer_scalars(buffer: &OptimizedBuffer) -> Vec<char> {
    buffer
        .cells()
        .iter()
        .filter_map(|cell| cell.content.as_char())
        .collect()
}

pub(super) fn unchecked_raw_text_draw(buffer: &mut OptimizedBuffer, text: &str) {
    for (x, scalar) in text.chars().enumerate() {
        let Ok(x) = u32::try_from(x) else {
            return;
        };
        buffer.set(x, 0, cellblit::Cell::new(scalar, Style::NONE));
    }
}

pub(super) fn path(value: &str) -> Result<RepoPath, io::Error> {
    RepoPath::parse(value).map_err(|error| io::Error::other(format!("{error:?}")))
}

pub(super) fn ensure(condition: bool, message: &str) -> TestResult {
    if condition {
        Ok(())
    } else {
        Err(io::Error::other(message).into())
    }
}

pub(super) fn ensure_grid(actual: &str, expected: &str, message: &str) -> TestResult {
    if actual == expected {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "{message}\nexpected: {expected:?}\nactual:   {actual:?}"
        ))
        .into())
    }
}
