use cellblit::OptimizedBuffer;

pub fn buffer_to_lines(buffer: &OptimizedBuffer) -> Vec<String> {
    let (w, h) = buffer.size();
    let mut lines = Vec::new();
    for y in 0..h {
        let mut line = String::new();
        for x in 0..w {
            let cell = buffer.get(x, y).unwrap();
            if let Some(text) = cell.content.as_str_without_pool() {
                line.push_str(&text);
            } else {
                line.push(' ');
            }
        }
        lines.push(line);
    }
    lines
}

pub fn strip_ansi(input: &str) -> String {
    let mut out = String::new();
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch != '\u{1b}' {
            out.push(ch);
            continue;
        }

        match chars.next() {
            Some('[') => {
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(next) = chars.next() {
                    if next == '\u{7}' {
                        break;
                    }
                    if next == '\u{1b}' && matches!(chars.peek(), Some('\\')) {
                        chars.next();
                        break;
                    }
                }
            }
            Some(other) => out.push(other),
            None => break,
        }
    }

    out
}
