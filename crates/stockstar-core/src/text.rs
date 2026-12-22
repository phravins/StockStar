/// Makes text from a filing or a feed safe to draw in a terminal.
///
/// Control characters could carry escape sequences, and the invisible
/// direction and zero-width characters could make one name look like another,
/// so both are dropped. Runs of whitespace become a single space.
pub fn clean_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut pending_space = false;
    for ch in raw.chars() {
        if ch.is_whitespace() {
            pending_space = !out.is_empty();
        } else if !ch.is_control() && !is_invisible_format(ch) {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    out
}

fn is_invisible_format(ch: char) -> bool {
    matches!(ch,
        '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{FEFF}'
        | '\u{200B}'..='\u{200F}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{206F}'
        | '\u{FFF9}'..='\u{FFFB}'
        | '\u{E0000}'..='\u{E007F}')
}

#[cfg(test)]
mod tests {
    use super::clean_text;

    #[test]
    fn drops_escape_sequences() {
        assert_eq!(clean_text("Acme\u{1b}[2J Ltd\u{7}"), "Acme[2J Ltd");
        assert_eq!(clean_text("a\u{9b}31mb"), "a31mb");
    }

    #[test]
    fn drops_direction_overrides_and_zero_width() {
        assert_eq!(clean_text("Ac\u{202e}me\u{200b} Ltd"), "Acme Ltd");
    }

    #[test]
    fn collapses_whitespace_and_trims() {
        assert_eq!(clean_text("  Acme \n\t Ltd  "), "Acme Ltd");
        assert_eq!(clean_text(" \n "), "");
    }

    #[test]
    fn keeps_other_scripts() {
        assert_eq!(clean_text("टाटा 日本"), "टाटा 日本");
    }
}
