//! The web addresses the editor opens, as egui's `Ui::hyperlink` and `Context::open_url` ask: in the system's browser.

use crate::platform::dialogs;

/// Opens `url` in the user's browser, if it is a web address; the log says when it was not opened, without the address,
/// which may hold what is the user's.
pub(crate) fn open(url: &str) {
    if !is_web_address(url) {
        log::warn!("the editor opens web addresses alone: a link of another kind was not opened");
    } else if !dialogs::open_url(url) {
        log::warn!("the system did not open the editor's link in a browser");
    }
}

/// Whether `url` is an `http` or `https` address with nothing in it an address writes in escapes: the system opens any
/// other with whatever program its scheme names, or runs the file it names, and on Windows a quote in it could end the
/// address on the browser's command line.
fn is_web_address(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        && !rest.is_empty()
        && !rest.contains(|c: char| c.is_whitespace() || c.is_control() || c == '"')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_web_address_is_opened() {
        for url in [
            "https://example.com/manual?page=1#top",
            "HTTP://localhost:8080",
            "https://example.com/설명서",
        ] {
            assert!(is_web_address(url), "{url}");
        }
        for url in [
            "",
            "https://",
            "example.com",
            "file:///Applications/Calculator.app",
            "mailto:someone@example.com",
            "C:\\Windows\\System32\\calc.exe",
            "https://example.com/\" --flag",
            "https://example.com/a b",
            "https://example.com/\n",
        ] {
            assert!(!is_web_address(url), "{url}");
        }
    }
}
