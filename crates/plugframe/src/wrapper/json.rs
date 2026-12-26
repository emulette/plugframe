//! The JSON the adapters write of a plugin for cargo-plugframe, as text: a string of it.

/// `text` as a JSON string, quoted.
pub fn json_string(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for character in text.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            character if character < ' ' => {
                quoted.push_str(&format!("\\u{:04X}", u32::from(character)));
            }
            character => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_s_quotes_backslashes_and_control_characters_are_escaped_and_the_rest_is_as_it_is() {
        assert_eq!(
            json_string("게인 \"Gain\" \\ a\n🎚"),
            r#""게인 \"Gain\" \\ a\u000A🎚""#
        );
    }
}
