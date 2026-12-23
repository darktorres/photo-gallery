//! Text built in memory: formatted pieces added to one string ([`Text`]), and bytes as hex digits ([`hex`],
//! [`hex_upper`]).

use alloc::string::String;
use core::fmt::{self, Write as _};

/// Text built piece by piece. Memory refuses no write, so adding a piece returns nothing.
#[derive(Debug, Default)]
pub struct Text(String);

impl Text {
    /// Empty text.
    pub const fn new() -> Text {
        Text(String::new())
    }

    /// Adds a formatted piece: `text.add(format_args!("{name}={value}"))`.
    pub fn add(&mut self, piece: fmt::Arguments<'_>) {
        let written = self.0.write_fmt(piece);
        // A string takes every write: the error can only be a `Display` of ours that refuses its own value.
        debug_assert!(written.is_ok(), "a value refused to be written as text");
    }

    /// Adds a formatted piece and ends the line.
    pub fn line(&mut self, piece: fmt::Arguments<'_>) {
        self.add(piece);
        self.0.push('\n');
    }

    /// Whether nothing was added yet.
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The text so far.
    pub const fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// The text.
    pub fn finish(self) -> String {
        self.0
    }
}

/// `bytes` as hex, two lower-case digits for each byte.
pub fn hex(bytes: &[u8]) -> String {
    digits(bytes, |digit| digit)
}

/// `bytes` as hex, two upper-case digits for each byte.
pub fn hex_upper(bytes: &[u8]) -> String {
    digits(bytes, |digit| digit.to_ascii_uppercase())
}

/// The digits of `bytes`, each as `case` writes it.
fn digits(bytes: &[u8], case: fn(char) -> char) -> String {
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for &byte in bytes {
        // Each half is below 16, so each is one digit.
        let halves = [byte >> 4, byte & 0x0F];
        out.extend(halves.into_iter().filter_map(|half| char::from_digit(u32::from(half), 16)).map(case));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_built_from_pieces_and_lines() {
        let mut text = Text::new();
        assert!(text.is_empty());
        text.add(format_args!("{}={}", "a", 1));
        text.line(format_args!(";"));
        text.line(format_args!("{:>3}", 2));
        assert_eq!(text.as_str(), "a=1;\n  2\n");
        assert_eq!(text.finish(), "a=1;\n  2\n");
    }

    #[test]
    fn hex_has_two_digits_for_each_byte() {
        assert_eq!(hex(&[0x00, 0x0A, 0xF0, 0xFF]), "000af0ff");
        assert_eq!(hex_upper(&[0x00, 0x0A, 0xF0, 0xFF]), "000AF0FF");
        assert_eq!(hex(&[]), "");
    }
}
