// Exact own-project DXF helper snapshot, 2026-12-01; test only.
pub fn decode_text(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '{' || c == '}' {
            continue;
        }
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('P') => out.push('\n'),
            Some('~') => out.push(' '),
            Some('\\') => out.push('\\'),
            Some('U') => {
                if chars.next() == Some('+') {
                    let hex = chars.by_ref().take(4).collect::<String>();
                    if let Ok(v) = u32::from_str_radix(&hex, 16) {
                        if let Some(c) = char::from_u32(v) {
                            out.push(c);
                        }
                    }
                }
            }
            Some('L' | 'l' | 'O' | 'o') => {}
            Some(_) => {
                while chars.peek().is_some_and(|c| *c != ';') {
                    chars.next();
                }
                if chars.peek() == Some(&';') {
                    chars.next();
                }
            }
            None => {}
        }
    }
    out
}
