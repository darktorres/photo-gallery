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

/// Every parse the sweep makes of a record, run to its end: the number of them that gave a value. A parse that returns
/// is the point; the count is what a second walk of the same bytes must give again.
fn walk_record(mut bytes: Vec<u8>) -> usize {
    let Ok(header) = record::parse(&mut bytes) else { return 0 };
    let mut parsed = 0;
    for attribute in record::attributes(&bytes, &header) {
        let Ok(a) = attribute else { break };
        parsed += match (a.kind, a.body) {
            (record::FILE_NAME, Body::Resident(v)) => usize::from(FileName::parse(v).is_ok()),
            (record::STANDARD_INFORMATION, Body::Resident(v)) => usize::from(record::security_id(v).is_some()),
            (record::REPARSE_POINT, Body::Resident(v)) => usize::from(record::reparse_tag(v).is_ok()),
            (record::ATTRIBUTE_LIST, Body::Resident(v)) => usize::from(record::list_entries(v).is_ok()),
            (_, Body::NonResident { pairs, start_vcn, .. }) => usize::from(runs::decode(pairs, start_vcn).is_ok()),
            _ => 0,
        };
    }
    parsed
}

/// The parsers that take bytes whole, and how many of them gave a value.
fn parse_all(bytes: &[u8]) -> usize {
    usize::from(runs::decode(bytes, 0).is_ok())
        + usize::from(boot::parse(bytes).is_ok())
        + usize::from(record::list_entries(bytes).is_ok())
        + usize::from(FileName::parse(bytes).is_ok())
        + usize::from(sds::block_entries(bytes, 0).is_ok())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    #[test]
    fn a_record_with_changed_bytes_never_panics(changes in prop::collection::vec((0usize..1024, any::<u8>()), 1..16)) {
        let mut bytes = file_record();
        for (at, v) in changes {
            bytes[at] = v;
        }
        let parsed = walk_record(bytes.clone());
        prop_assert_eq!(walk_record(bytes), parsed, "the same bytes walk the same way");
    }

    #[test]
    fn random_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..2048)) {
        let mut padded = bytes.clone();
        padded.resize(1024, 0);
        padded[..4].copy_from_slice(b"FILE");
        let parsed = walk_record(padded.clone());
        prop_assert_eq!(walk_record(padded), parsed, "the same bytes walk the same way");
        prop_assert_eq!(parse_all(&bytes), parse_all(&bytes), "the same bytes parse the same way");
    }
}

#[test]
fn the_unmutated_record_parses() {
    let mut rec = file_record();
    let header = record::parse(&mut rec).unwrap();
    assert_eq!(record::attributes(&rec, &header).filter_map(Result::ok).count(), 5);
}
