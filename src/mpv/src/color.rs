//! Parses any color string mpv emits or accepts (see
//! `third_party/mpv/options/m_option.c:2079-2147`).

use cozyfin_color::{MalformedColor, Rgb};

/// # Errors
/// [`MalformedColor`] when `s` is no form mpv emits.
pub fn parse(s: &str) -> Result<Rgb, MalformedColor> {
    cozyfin_color::parse_mpv(s.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_is_an_error() {
        assert!(parse("").is_err());
    }

    #[test]
    fn forwards_to_cozyfin_color() {
        // Trust cozyfin-color's test suite for the parser itself; just verify
        // wiring with one round-trip.
        assert_eq!(parse("#ff112233"), cozyfin_color::parse_mpv(b"#ff112233"));
    }
}
