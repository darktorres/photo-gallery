//! The order folder names show in, as Windows shows them (Explorer's): the user's locale, ignoring case, with digit runs
//! as numbers (`img9` before `img10`), and punctuation such as `_` before the letters. The keys are for showing only.
//! Identity and the catalog's own order stay the upcase key (`PathRules::name_key`), which the tree and the grid break
//! ties by. Off Windows there is no such collation, and [`name_key`] is `None`: the callers keep their own order.

/// The sort key of a folder name's bytes: keys compare as the names sort. Names are WTF-8; one that is not valid UTF-8
/// (an unpaired surrogate) is shown with U+FFFD in its place, so its key is that of the replaced text.
pub type NameKey = Box<dyn Fn(&[u8]) -> Vec<u8>>;

/// The user's name order, or `None` where Windows' collation is not there (the user's locale doesn't sort).
#[cfg(windows)]
pub fn name_key() -> Option<NameKey> {
    if !windows::sorts() {
        return None;
    }
    let key: NameKey = Box::new(windows::name_sort_key);
    Some(key)
}

/// The user's name order, or `None` where Windows' collation is not there.
#[cfg(not(windows))]
pub fn name_key() -> Option<NameKey> {
    None
}

#[cfg(windows)]
#[expect(unsafe_code, reason = "LCMapStringEx is a Windows API with no safe wrapper in the windows-sys bindings")]
mod windows {
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Globalization::{LCMAP_SORTKEY, LCMapStringEx, NORM_IGNORECASE, SORT_DIGITSASNUMBERS};

    /// The flags of a key: case ignored, and digit runs compared by value.
    const FLAGS: u32 = LCMAP_SORTKEY | NORM_IGNORECASE | SORT_DIGITSASNUMBERS;

    /// Whether the user's default locale (the null name `LCMapStringEx` takes for it) sorts here: a probe of one letter
    /// tells whether the call works at all.
    pub(super) fn sorts() -> bool {
        !sort_key(&[u16::from(b'a')]).is_empty()
    }

    /// The sort key of a name's bytes (WTF-8, shown with U+FFFD for a part that is not UTF-8) in the user's locale.
    pub(super) fn name_sort_key(name: &[u8]) -> Vec<u8> {
        let text: Vec<u16> = String::from_utf8_lossy(name).encode_utf16().collect();
        sort_key(&text)
    }

    /// The sort key of UTF-16 text: `LCMapStringEx` sizes it (in bytes), then fills it. An empty name is an empty key, and
    /// a failed call gives an empty key too (every name then ties, and the caller's tie-break orders them).
    fn sort_key(text: &[u16]) -> Vec<u8> {
        if text.is_empty() {
            return Vec::new();
        }
        // A name of more than i32::MAX units is not a key the call can take: it ties, like a failed call.
        let Ok(len) = i32::try_from(text.len()) else { return Vec::new() };
        let src = text.as_ptr();
        // SAFETY: a null locale name is the user's default locale, and `src` points at `len` u16 units of `text`, which
        // lives across the call. With a null destination, the call only sizes the key and writes nothing.
        let bytes = unsafe { LCMapStringEx(null(), FLAGS, src, len, null_mut(), 0, null(), null(), 0) };
        let Ok(size) = usize::try_from(bytes) else { return Vec::new() };
        if size == 0 {
            return Vec::new();
        }
        let mut units = vec![0u16; size.div_ceil(2)];
        // SAFETY: as above, and `units` holds `size.div_ceil(2)` u16 units, so `size` bytes fit in its buffer.
        let written = unsafe { LCMapStringEx(null(), FLAGS, src, len, units.as_mut_ptr(), bytes, null(), null(), 0) };
        let Ok(written) = usize::try_from(written) else { return Vec::new() };
        if written == 0 {
            return Vec::new();
        }
        units.iter().flat_map(|u| u.to_le_bytes()).take(written).collect()
    }

    #[cfg(test)]
    mod tests {
        use super::{name_sort_key, sorts};

        #[test]
        fn the_user_locale_sorts_punctuation_first_digits_by_value_and_ignores_case() {
            assert!(sorts(), "Windows has a collation for the user's locale");
            let k = |s: &str| name_sort_key(s.as_bytes());
            assert!(k("_archive") < k("apple"), "underscore before letters");
            assert!(k("img9") < k("img10"), "digit runs by value");
            assert!(k("img2") < k("img10"));
            assert_eq!(k("Apple"), k("apple"), "case is ignored");
            assert!(k("Zebra") < k("Zoë"), "accents sort with their letter");
            assert!(k("").is_empty(), "an empty name is an empty key");
        }
    }
}
