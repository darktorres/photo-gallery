//! The NTFS boot sector: the volume's geometry (sector, cluster and file record sizes), where the MFT
//! starts, and the 64-bit serial. With record 0's `$DATA` runs (the MFT's extents), it is all a reader needs to find
//! every record, with no file system call.

use pg_model::bytes::ByteUnits;

use crate::bytes::{i64_at, u8_at, u16_at, u64_at};
use crate::error::{Error, Result};

/// The geometry of an NTFS volume, from its boot sector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Boot {
    /// Bytes per sector (512 or 4096).
    pub bytes_per_sector: u32,
    /// Bytes per cluster.
    pub bytes_per_cluster: u64,
    /// The volume's size in sectors.
    pub total_sectors: u64,
    /// The cluster the MFT starts at (record 0).
    pub mft_lcn: u64,
    /// The bytes of a file record segment (1024 on these volumes).
    pub record_size: u32,
    /// The volume's 64-bit serial number; its low 32 bits are the `dwVolumeSerialNumber` Windows reports.
    pub serial: u64,
}

impl Boot {
    /// The byte offset of the MFT's first record.
    pub fn mft_offset(&self) -> Option<u64> {
        self.mft_lcn.checked_mul(self.bytes_per_cluster)
    }
}

/// The geometry from `sector`, the volume's first 512 bytes (or more).
pub fn parse(sector: &[u8]) -> Result<Boot> {
    if sector.get(3..11) != Some(b"NTFS    ".as_slice()) {
        return Err(Error::Magic { what: "boot sector" });
    }
    if sector.get(510..512) != Some([0x55, 0xAA].as_slice()) {
        return Err(Error::Magic { what: "boot sector end" });
    }
    let bytes_per_sector = u32::from(u16_at(sector, 0x0B, "bytes per sector")?);
    if !bytes_per_sector.is_power_of_two() || !(512..=4096).contains(&bytes_per_sector) {
        return Err(Error::Malformed { what: "bytes per sector" });
    }
    // Sectors per cluster: a count up to 128; above it, the negative exponent of a power of two (clusters past 64 KiB).
    let spc = u8_at(sector, 0x0D, "sectors per cluster")?;
    let sectors_per_cluster: u64 = match spc {
        0 => return Err(Error::Malformed { what: "sectors per cluster" }),
        1..=0x80 if spc.is_power_of_two() => u64::from(spc),
        0xF4..=0xFF => 1u64 << (256 - u32::from(spc)),
        _ => return Err(Error::Malformed { what: "sectors per cluster" }),
    };
    let bytes_per_cluster = sectors_per_cluster * u64::from(bytes_per_sector);
    let total_sectors = u64_at(sector, 0x28, "total sectors")?;
    let mft_lcn = u64_at(sector, 0x30, "MFT cluster")?;
    let record_size = unit_size(u8_at(sector, 0x40, "clusters per record")?, bytes_per_cluster, "record size")?;
    let serial = i64_at(sector, 0x48, "serial")?.cast_unsigned();
    if mft_lcn.checked_mul(bytes_per_cluster).is_none() {
        return Err(Error::Malformed { what: "MFT cluster" });
    }
    Ok(Boot { bytes_per_sector, bytes_per_cluster, total_sectors, mft_lcn, record_size, serial })
}

/// A record size: a cluster count when positive, else `2^-n` bytes. Kept to the range NTFS uses.
fn unit_size(raw: u8, bytes_per_cluster: u64, what: &'static str) -> Result<u32> {
    let signed = i8::from_le_bytes([raw]);
    let size = if signed > 0 {
        u64::from(signed.unsigned_abs()).checked_mul(bytes_per_cluster)
    } else {
        let shift = u32::from(signed.unsigned_abs());
        (shift < 32).then(|| 1u64 << shift)
    };
    match size.and_then(|s| u32::try_from(s).ok()) {
        Some(s) if s.is_power_of_two() && (256..=64 * u32::KIB).contains(&s) => Ok(s),
        _ => Err(Error::Malformed { what }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth;

    #[test]
    fn the_geometry_of_a_typical_volume() {
        let sector = synth::boot_sector(512, 8, 0xC0000, -10, 0x2CAC_2355_AC23_18BA);
        let boot = parse(&sector).unwrap();
        assert_eq!(boot.bytes_per_sector, 512);
        assert_eq!(boot.bytes_per_cluster, 4096);
        assert_eq!(boot.mft_lcn, 0xC0000);
        assert_eq!(boot.mft_offset(), Some(0xC0000 * 4096));
        assert_eq!(boot.record_size, 1024, "-10 is 2^10 bytes");
        assert_eq!(boot.serial, 0x2CAC_2355_AC23_18BA);
    }

    #[test]
    fn a_large_cluster_is_a_negative_exponent() {
        let mut sector = synth::boot_sector(512, 8, 4, -10, 1);
        sector[0x0D] = 0xF8; // 2^8 sectors: 128 KiB clusters
        assert_eq!(parse(&sector).unwrap().bytes_per_cluster, 128 * u64::KIB);
    }

    #[test]
    fn not_ntfs_is_an_error() {
        let mut sector = synth::boot_sector(512, 8, 4, -10, 1);
        sector[3..11].copy_from_slice(b"FAT32   ");
        assert_eq!(parse(&sector), Err(Error::Magic { what: "boot sector" }));
        let mut odd = synth::boot_sector(512, 8, 4, -10, 1);
        odd[0x0D] = 3;
        assert!(matches!(parse(&odd), Err(Error::Malformed { .. })));
    }
}
