//! Text cut to fit CLAP's fixed buffers, which clack cuts at a byte and so could split a character.

/// The bytes a name holds: `CLAP_NAME_SIZE`, 256, less its nul.
pub(crate) const NAME_BYTES: usize = 255;
/// The bytes a path holds, as a parameter's module: `CLAP_PATH_SIZE`, 1024, less its nul.
pub(crate) const PATH_BYTES: usize = 1023;

/// `text` up to `bytes` long, cut before a character that would not fit whole.
pub(crate) fn fitting(text: &str, bytes: usize) -> &str {
    &text[..text.floor_char_boundary(bytes)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_cut_before_a_character_that_does_not_fit() {
        assert_eq!(fitting("Gain", NAME_BYTES), "Gain");
        assert_eq!(
            fitting("게인", 4),
            "게",
            "a character of 3 bytes is not split"
        );
        assert_eq!(fitting("게인", 6), "게인");
        assert_eq!(fitting("게", 2), "");
    }
}
