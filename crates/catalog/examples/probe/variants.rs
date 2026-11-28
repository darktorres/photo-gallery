//! The variants a probe runs: the names on its command line, or all of them.

use crate::result::Result;

/// The variants a probe runs: those named on its command line, in the order named, or all of them when none is named. A
/// name that is not one of `variants` is the error, which lists them.
pub(crate) fn chosen<'v, V: AsRef<str>>(named: &[&str], variants: &'v [V]) -> Result<Vec<&'v V>> {
    if named.is_empty() {
        return Ok(variants.iter().collect());
    }
    named
        .iter()
        .map(|&name| {
            variants.iter().find(|v| v.as_ref() == name).ok_or_else(|| {
                let all: Vec<&str> = variants.iter().map(AsRef::as_ref).collect();
                format!("no variant {name}; the variants are {}", all.join(", ")).into()
            })
        })
        .collect()
}
