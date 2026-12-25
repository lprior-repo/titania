#[must_use]
pub fn is_hidden_char(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch,
            '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{2069}'
                | '\u{FEFF}'
        )
}

#[must_use]
pub fn single_line(raw: &str) -> String {
    raw.chars().map(|ch| if is_hidden_char(ch) { ' ' } else { ch }).collect()
}
