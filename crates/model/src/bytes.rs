//! The units a size in bytes is written in: `4 * u64::MIB`, `64 * usize::KIB`.
//!
//! Every size in the workspace is a count of bytes, and a size that is a round number of them is written with these units,
//! in the type the size has: no other file defines a unit of its own, nor spells one as a shift or as `* 1024`
//! (`tools/boundaries.py`, its rule 10, with the numbers that are no size listed in `tools/size-allow.txt`).

/// The binary units of a size, in bytes: what a number type writes them as.
pub trait ByteUnits {
    /// One kibibyte: 1,024 bytes.
    const KIB: Self;
    /// One mebibyte: 1,024 KiB.
    const MIB: Self;
    /// One gibibyte: 1,024 MiB.
    const GIB: Self;
}

macro_rules! byte_units {
    ($($number:ty: $kib:literal),+) => {$(
        impl ByteUnits for $number {
            const KIB: $number = $kib;
            const MIB: $number = $kib * $kib;
            const GIB: $number = $kib * $kib * $kib;
        }
    )+};
}

// The types a size has: in a file (`u64`), in memory (`usize`), in SQLite (`i64`), in a C call (`i32`, `u32`), and shown
// (`f64`). Each holds a GiB exactly.
byte_units!(u64: 1024, usize: 1024, i64: 1024, i32: 1024, u32: 1024, f64: 1024.0);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_unit_is_the_same_bytes_in_every_type() {
        assert_eq!([u64::KIB, u64::MIB, u64::GIB], [1_024, 1_048_576, 1_073_741_824]);
        assert_eq!([usize::KIB, usize::MIB, usize::GIB], [1_024, 1_048_576, 1_073_741_824]);
        assert_eq!([i64::KIB, i64::MIB, i64::GIB], [1_024, 1_048_576, 1_073_741_824]);
        assert_eq!([i32::KIB, i32::MIB, i32::GIB], [1_024, 1_048_576, 1_073_741_824]);
        assert_eq!([u32::KIB, u32::MIB, u32::GIB], [1_024, 1_048_576, 1_073_741_824]);
        assert_eq!([f64::KIB, f64::MIB, f64::GIB], [1_024.0, 1_048_576.0, 1_073_741_824.0]);
    }
}
