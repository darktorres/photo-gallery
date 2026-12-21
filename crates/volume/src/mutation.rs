//! The mutation tests: every parser, given a valid structure with bytes changed (or bytes at random), returns a value or
//! an error, never panics, and ends (each walk advances or stops). The walks are bounded by their input, so a hang shows
//! as a test that does not end.

use proptest::prelude::*;

use crate::record::{self, Body, FileName, FileRef, namespace};
use crate::runs::{self, Run};
use crate::{boot, sds, synth};

/// A valid file record, as on disk (fixups in place): the attributes the record sweep reads.
fn file_record() -> Vec<u8> {
    synth::record(
        1024,
        0x22,
        3,
        0x1,
        0,
        &[
            synth::resident(record::STANDARD_INFORMATION, &[], &synth::standard_information(0x100)),
            synth::resident(
                record::ATTRIBUTE_LIST,
                &[],
                &synth::attribute_list(&[(record::DATA, 0, FileRef(0x22 | (3 << 48)), 0)]),
            ),
            synth::resident(
                record::FILE_NAME,
                &[],
                &synth::file_name(FileRef(5), "IMG_0001.jpg", 0x20, 0, namespace::WIN32_AND_DOS),
            ),
            synth::non_resident(
                record::DATA,
                &[],
                0,
                3,
                &synth::encode_runs(&[Run { vcn: 0, lcn: Some(0x1234), clusters: 4 }]),
                4 * 4096,
            ),
            synth::resident(record::REPARSE_POINT, &[], &0x8000_0017u32.to_le_bytes()),
        ],
    )
}

/// Every parse the sweep makes of a record, run to its end; the result does not matter, only that it returns.
fn walk_record(mut bytes: Vec<u8>) {
    let Ok(header) = record::parse(&mut bytes) else { return };
    for attribute in record::attributes(&bytes, &header) {
        let Ok(a) = attribute else { break };
        match (a.kind, a.body) {
            (record::FILE_NAME, Body::Resident(v)) => {
                let _ = FileName::parse(v).map(|n| n.units().count());
            }
            (record::STANDARD_INFORMATION, Body::Resident(v)) => {
                let _ = record::security_id(v);
            }
            (record::REPARSE_POINT, Body::Resident(v)) => {
                let _ = record::reparse_tag(v);
            }
            (record::ATTRIBUTE_LIST, Body::Resident(v)) => {
                let _ = record::list_entries(v);
            }
            (_, Body::NonResident { pairs, start_vcn, .. }) => {
                let _ = runs::decode(pairs, start_vcn);
            }
            _ => {}
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    #[test]
    fn a_record_with_changed_bytes_never_panics(changes in prop::collection::vec((0usize..1024, any::<u8>()), 1..16)) {
        let mut bytes = file_record();
        for (at, v) in changes {
            bytes[at] = v;
        }
        walk_record(bytes);
    }

    #[test]
    fn random_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..2048)) {
        let mut padded = bytes.clone();
        padded.resize(1024, 0);
        padded[..4].copy_from_slice(b"FILE");
        walk_record(padded);
        let _ = runs::decode(&bytes, 0);
        let _ = boot::parse(&bytes);
        let _ = record::list_entries(&bytes);
        let _ = FileName::parse(&bytes);
        let _ = sds::block_entries(&bytes, 0);
    }
}

#[test]
fn the_unmutated_record_parses() {
    let mut rec = file_record();
    let header = record::parse(&mut rec).unwrap();
    assert_eq!(record::attributes(&rec, &header).filter_map(Result::ok).count(), 5);
}
