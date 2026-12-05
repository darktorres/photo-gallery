//! A file's verdict: reject, maybe or pick, or none (`None`, as a rating is absent when unrated). The catalog keeps it
//! and no file does: it is the user's cull of the library, not a fact about the picture.

/// What the user decided about a file. A file with no verdict has `None`, so a verdict is always one of these three.
/// Serialized as its number ([`Verdict::code`]): 1 reject, 2 maybe, 3 pick. A number outside 1 to 3 doesn't read.
#[cfg_attr(feature = "specta", derive(specta::Type), specta(type = u8))]
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub enum Verdict {
    /// Rejected. Hidden from the lists by default.
    Reject = 1,
    /// Maybe: not decided yet.
    Maybe = 2,
    /// Picked.
    Pick = 3,
}

/// Why a number is refused as a verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerdictError {
    /// Zero is no verdict: that is none (`None`), not a verdict.
    NoVerdict,
    /// The number is not one of the verdicts.
    Unknown(u8),
}

impl core::fmt::Display for VerdictError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::NoVerdict => write!(f, "0 is no verdict: a file with none has no verdict"),
            Self::Unknown(code) => write!(f, "{code} is not a verdict: 1 reject, 2 maybe, 3 pick"),
        }
    }
}

impl core::error::Error for VerdictError {}

impl TryFrom<u8> for Verdict {
    type Error = VerdictError;

    fn try_from(code: u8) -> Result<Verdict, VerdictError> {
        match code {
            0 => Err(VerdictError::NoVerdict),
            _ => Verdict::from_code(code).ok_or(VerdictError::Unknown(code)),
        }
    }
}

impl From<Verdict> for u8 {
    fn from(verdict: Verdict) -> u8 {
        verdict.code()
    }
}

impl Verdict {
    /// The stored number: 1 reject, 2 maybe, 3 pick. [`Verdict::from_code`] reads it back.
    pub const fn code(self) -> u8 {
        match self {
            Verdict::Reject => 1,
            Verdict::Maybe => 2,
            Verdict::Pick => 3,
        }
    }

    /// The verdict a stored number stands for, `None` for any number that is not one of them.
    pub const fn from_code(code: u8) -> Option<Verdict> {
        match code {
            1 => Some(Verdict::Reject),
            2 => Some(Verdict::Maybe),
            3 => Some(Verdict::Pick),
            _ => None,
        }
    }
}

/// The stored number of a reject, as the SQL literal that tests it (`concat!`): the one spelling of the reject's number
/// for the SQL, beside [`Verdict::code`] for Rust. The query compiler's test pins it to `Verdict::Reject.code()`.
#[macro_export]
macro_rules! verdict_reject {
    () => {
        "1"
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_verdict_reads_back_from_its_number() {
        for verdict in [Verdict::Reject, Verdict::Maybe, Verdict::Pick] {
            assert_eq!(Verdict::from_code(verdict.code()), Some(verdict));
            assert_eq!(Verdict::try_from(u8::from(verdict)), Ok(verdict));
        }
        assert_eq!(Verdict::Reject.code(), 1);
        assert_eq!(Verdict::Maybe.code(), 2);
        assert_eq!(Verdict::Pick.code(), 3);
    }

    #[test]
    fn zero_and_numbers_past_pick_are_not_verdicts() {
        assert_eq!(Verdict::try_from(0), Err(VerdictError::NoVerdict));
        assert_eq!(Verdict::try_from(4), Err(VerdictError::Unknown(4)));
        assert_eq!(Verdict::try_from(u8::MAX), Err(VerdictError::Unknown(u8::MAX)));
        assert_eq!(Verdict::from_code(0), None);
        assert_eq!(Verdict::from_code(4), None);
    }

    #[test]
    fn a_verdict_serializes_as_its_number() {
        assert_eq!(serde_json::to_string(&Verdict::Pick).unwrap(), "3");
        assert_eq!(serde_json::from_str::<Verdict>("2").unwrap(), Verdict::Maybe);
        assert!(serde_json::from_str::<Verdict>("0").is_err());
        assert!(serde_json::from_str::<Verdict>("4").is_err());
    }
}
