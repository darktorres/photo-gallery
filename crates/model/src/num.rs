//! Numeric conversions the app computes with: integers to floats (the counts, sizes and timestamps), `u32` to `usize`
//! (indexes and dimensions) and floats to integers. A float-to-integer `as` saturates by the language's rule (below the
//! target's range is its minimum, above it its maximum, NaN is 0, and the fraction is dropped), so a caller clamps only
//! to a narrower range of its own domain, never to the target type's. Each helper is the one `as` for its conversion,
//! and the expect on it states why that conversion is exact or safe, so the call sites carry no expect.
//!
//! The numbers the Qt edge carries (D29) are here as well: a file's [`Rank`], a layout position in 2^-32 px
//! ([`LayoutY`]), the catalog's size bound ([`MAX_CATALOG_BYTES`]) and the exact `real` a rank crosses as
//! ([`rank_to_qml`], [`rank_from_qml`]).

use alloc::format;
use alloc::string::String;

// `usize` holds every `u32`, so `index` never saturates.
const _: () = assert!(usize::BITS >= 32);

/// A `u32` (a dimension, offset or index) as a `usize`. Saturates at `usize::MAX`, which is at least `u32::MAX` on every
/// target, so the saturation is never reached.
pub fn index(x: u32) -> usize {
    usize::try_from(x).unwrap_or(usize::MAX)
}

/// A count held as a `usize` (of items, rows, files or pixels, counted in memory) as the `u64` the notices, the progress
/// counters and the stored counts take. It saturates: a count past `u64`'s range is `u64::MAX`.
pub fn count_u64(x: usize) -> u64 {
    u64::try_from(x).unwrap_or(u64::MAX)
}

/// A count (of items, pixels, rows or lines) as an `f64`.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "an f64 holds integers exactly up to 2^53, which no count the app holds reaches"
)]
pub fn count(x: usize) -> f64 {
    x as f64
}

/// A byte size, a count of 100 ns ticks, or a pass's count of files, as an `f64`.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "an f64 holds integers exactly up to 2^53 (9 PB of bytes), which no size the app holds reaches"
)]
pub fn size(x: u64) -> f64 {
    x as f64
}

/// A count of instructions or cycles, in millions, as the probes show it: whole millions with an `M` label, so the unit
/// is never implied.
pub fn millions(count: f64) -> String {
    format!("{:.0} M", count / 1e6)
}

/// A signed value, such as a timestamp in milliseconds, as an `f64`.
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "an f64 holds integers exactly up to 2^53, which no timestamp or signed count the app holds reaches"
)]
pub fn signed(x: i64) -> f64 {
    x as f64
}

/// A float as an `f32`, rounded to the nearest value; one past `f32`'s finite range is an infinity of its sign.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "the cast rounds to the nearest f32 by the language's rule, an infinity past its range"
)]
pub fn f64_to_f32(x: f64) -> f32 {
    x as f32
}

/// A float as a `u8`, its fraction dropped. It saturates at `u8`'s range, and NaN is 0.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a float-to-integer cast saturates by the language's rule, NaN to 0, and drops the fraction"
)]
pub fn f64_to_u8(x: f64) -> u8 {
    x as u8
}

/// A float as a `u16`, its fraction dropped. It saturates at `u16`'s range, and NaN is 0.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a float-to-integer cast saturates by the language's rule, NaN to 0, and drops the fraction"
)]
pub fn f64_to_u16(x: f64) -> u16 {
    x as u16
}

/// A float as a `u32`, its fraction dropped. It saturates at `u32`'s range, and NaN is 0.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a float-to-integer cast saturates by the language's rule, NaN to 0, and drops the fraction"
)]
pub fn f64_to_u32(x: f64) -> u32 {
    x as u32
}

/// A float as a `u64`, its fraction dropped. It saturates at `u64`'s range, and NaN is 0.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a float-to-integer cast saturates by the language's rule, NaN to 0, and drops the fraction"
)]
pub fn f64_to_u64(x: f64) -> u64 {
    x as u64
}

/// A float as a `usize`, its fraction dropped. It saturates at `usize`'s range, and NaN is 0.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a float-to-integer cast saturates by the language's rule, NaN to 0, and drops the fraction"
)]
pub fn f64_to_usize(x: f64) -> usize {
    x as usize
}

/// A float as a count of pixels or lines, its fraction dropped: clamped to `u32`'s range (no picture's side passes it),
/// then as a `usize`. NaN and negatives are 0.
pub fn f64_to_pixels(x: f64) -> usize {
    f64_to_usize(x.clamp(0.0, f64::from(u32::MAX)))
}

/// A float as an `i32`, its fraction dropped. It saturates at `i32`'s range, and NaN is 0.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a float-to-integer cast saturates by the language's rule, NaN to 0, and drops the fraction"
)]
pub fn f64_to_i32(x: f64) -> i32 {
    x as i32
}

/// A float as an `i64`, its fraction dropped. It saturates at `i64`'s range, and NaN is 0.
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a float-to-integer cast saturates by the language's rule, NaN to 0, and drops the fraction"
)]
pub fn f64_to_i64(x: f64) -> i64 {
    x as i64
}

/// `x` rounded to a whole number, halves away from zero, as `f64::round` does. `round` is not in `core` on a stable
/// toolchain, and this crate is `no_std`. It is exact for every float: from 2^52 up a float is already whole, and below
/// it the truncation to `i64` is exact, so the fraction left over is too. NaN and the infinities come back as they are.
pub fn round_half_away(x: f64) -> f64 {
    const WHOLE: f64 = 4_503_599_627_370_496.0; // 2^52
    if x.is_nan() || x.abs() >= WHOLE {
        return x;
    }
    let truncated = signed(f64_to_i64(x));
    let rounded = match x - truncated {
        fraction if fraction >= 0.5 => truncated + 1.0,
        fraction if fraction <= -0.5 => truncated - 1.0,
        _ => truncated,
    };
    // A zero keeps the sign of `x`, as `f64::round` does: `round(-0.4)` is `-0.0`.
    if rounded == 0.0 { 0.0_f64.copysign(x) } else { rounded }
}

/// The most bytes a catalog holds: SQLite's page numbers are `u32`, and a page is at most 65,536 bytes, so the bound is
/// 2^32 × 2^16 = 2^48. A count the Qt edge carries (a rank, a row) is below it, so it is exact as a `real` (D29).
pub const MAX_CATALOG_BYTES: u64 = 1 << 48;
const _: () = assert!(MAX_CATALOG_BYTES == 4_294_967_296 * 65_536, "u32 page numbers times the largest page");

/// 2^53: the integers an `f64` (a QML `real`) holds exactly. Below it a whole number round-trips; from it up one may not.
const QML_EXACT: u64 = 1 << 53;
/// [`QML_EXACT`] as the `f64` it is.
const QML_EXACT_F64: f64 = 9_007_199_254_740_992.0;

/// A file's place in a list's grid order, counted from 0. Below [`MAX_CATALOG_BYTES`] by the catalog's bound, and
/// serialized as the number.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Rank(u64);

impl Rank {
    /// The rank `n`.
    pub const fn new(n: u64) -> Rank {
        Rank(n)
    }

    /// The rank's number.
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// A y position in a grid's layout, in units of 2^-32 px. Row pitches add up exactly in integers, where a `f32` drifts
/// past about 2^24 px (D29). At 2^48 rows of 100 px each the position is about 2^55 px, so `u128` holds it with room.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct LayoutY(u128);

impl LayoutY {
    /// The top of the layout.
    pub const ZERO: LayoutY = LayoutY(0);
    /// How many bits of a position are its fraction: a position is its whole pixels shifted left by this, plus the
    /// fraction.
    pub const FRACTION_BITS: u32 = 32;

    /// The position `local_px` whole pixels below `base`; `None` past `u128`'s range.
    pub fn from_local(base: LayoutY, local_px: u32) -> Option<LayoutY> {
        base.checked_add(LayoutY(u128::from(local_px) << Self::FRACTION_BITS))
    }

    /// The whole pixels from `base` down to this position, with the fraction dropped (a rectangle snaps to whole pixels,
    /// D29). `None` when this position is above `base`, or more than `u32::MAX` pixels below it.
    pub fn to_local(self, base: LayoutY) -> Option<u32> {
        let below = self.0.checked_sub(base.0)?;
        u32::try_from(below >> Self::FRACTION_BITS).ok()
    }

    /// The sum of two positions or spans, exact; `None` past `u128`'s range.
    pub fn checked_add(self, other: LayoutY) -> Option<LayoutY> {
        self.0.checked_add(other.0).map(LayoutY)
    }
}

/// A rank as the QML `real` it crosses the Qt edge as; `None` at 2^53 and above, where the `f64` stops holding every
/// integer. Catalog ranks are below [`MAX_CATALOG_BYTES`], so they always convert.
pub fn rank_to_qml(rank: Rank) -> Option<f64> {
    (rank.get() < QML_EXACT).then(|| size(rank.get()))
}

/// The rank a QML `real` names: `None` for NaN, an infinity, a negative, a fraction, or a value at or above 2^53.
/// The inverse of [`rank_to_qml`].
pub fn rank_from_qml(x: f64) -> Option<Rank> {
    // The range test rejects NaN (every comparison with it is false) and the infinities.
    if !(0.0..QML_EXACT_F64).contains(&x) {
        return None;
    }
    let rank = f64_to_u64(x);
    // In range, a whole number comes back as the same `f64`; a fraction is cut short and does not.
    (size(rank) == x).then_some(Rank(rank))
}

#[cfg(test)]
mod tests {
    use alloc::string::ToString;

    use super::*;

    /// The round-trip values of the numeric contract: 0, 2^31 ± 1 (and 2^31), 2^32 + 7, 2^46 and 2^48 − 1.
    const VALUES: [u64; 7] =
        [0, 2_147_483_647, 2_147_483_648, 2_147_483_649, 4_294_967_303, 70_368_744_177_664, MAX_CATALOG_BYTES - 1];

    #[test]
    fn a_rank_round_trips_through_qml() {
        for n in VALUES {
            let rank = Rank::new(n);
            assert_eq!(rank_to_qml(rank).and_then(rank_from_qml), Some(rank), "{n}");
        }
    }

    #[test]
    fn a_rank_serializes_as_its_number() {
        for n in VALUES {
            let text = serde_json::to_string(&Rank::new(n)).unwrap();
            assert_eq!(text, n.to_string());
            assert_eq!(serde_json::from_str::<Rank>(&text).unwrap(), Rank::new(n));
        }
    }

    #[test]
    fn a_qml_real_is_a_rank_only_as_a_whole_number_below_2_53() {
        for x in
            [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.5, 2.000_000_1, -0.5, -1.0, 9_007_199_254_740_992.0, 1.0e300]
        {
            assert_eq!(rank_from_qml(x), None, "{x}");
        }
        assert_eq!(rank_from_qml(9_007_199_254_740_991.0), Some(Rank::new((1 << 53) - 1)));
        assert_eq!(rank_from_qml(0.0), Some(Rank::new(0)));
        assert_eq!(rank_from_qml(-0.0), Some(Rank::new(0)));
        assert_eq!(rank_to_qml(Rank::new(1 << 53)), None);
        assert_eq!(rank_to_qml(Rank::new(u64::MAX)), None);
    }

    #[test]
    fn a_layout_position_is_whole_pixels_plus_an_exact_fraction() {
        let base = LayoutY::from_local(LayoutY::ZERO, 7).unwrap();
        for n in [0, 1, 2_147_483_647, 2_147_483_648, u32::MAX] {
            let at = LayoutY::from_local(base, n).unwrap();
            assert_eq!(at.to_local(base), Some(n));
            if n > 0 {
                assert_eq!(base.to_local(at), None, "above the base");
            }
        }
        // Three whole pixels and a half: the half is dropped.
        assert_eq!(LayoutY((3 << 32) | (1 << 31)).to_local(LayoutY::ZERO), Some(3));
        assert_eq!(LayoutY::from_local(LayoutY(u128::MAX), 1), None);
    }

    #[test]
    fn layout_sums_associate_exactly() {
        let values = [
            LayoutY::ZERO,
            LayoutY(1),
            LayoutY(1 << 32),
            LayoutY((1 << 32) + 7),
            LayoutY(1 << 95),
            LayoutY(((1 << 48) - 1) << 32),
        ];
        for a in values {
            for b in values {
                for c in values {
                    let left = a.checked_add(b).and_then(|ab| ab.checked_add(c));
                    let right = b.checked_add(c).and_then(|bc| a.checked_add(bc));
                    assert_eq!(left, right);
                    assert_eq!(left, Some(LayoutY(a.0 + b.0 + c.0)));
                }
            }
        }
        assert_eq!(LayoutY(u128::MAX).checked_add(LayoutY(1)), None);
    }
}
