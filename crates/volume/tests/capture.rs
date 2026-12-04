//! The captured records (`tests/captures/<source>-<folder>/record-<n>.bin`): directory records read raw from C: and E:
//! on 2026-12-02 (a scratch fixture's folders, captured after a flush, with the bytes past what each record uses
//! zeroed), parsed here and by the `mft` crate, the plan's oracle.

use std::path::Path;

/// FILETIME ticks from nanoseconds since the Unix epoch (the oracle's timestamps).
fn ticks(nanos: i128) -> Option<i64> {
    i64::try_from(nanos / 100).ok()?.checked_add(116_444_736_000_000_000)
}

/// Every captured record parses the same with the `mft` crate (the plan's oracle): its header, and each attribute's type,
/// name, ID, form, sizes, runs, and the `$FILE_NAME` values.
#[test]
#[expect(
    clippy::as_conversions,
    reason = "the oracle's attribute type and namespace are #[repr] enums: `as` reads the discriminant"
)]
fn the_records_parse_as_the_mft_crate_parses_them() {
    use mft::attribute::header::ResidentialHeader;
    use mft::attribute::{MftAttributeContent, data_run::RunType};
    use pg_volume::record::{self, Body, FileName};
    use pg_volume::runs;

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("captures");
    let mut records = 0;
    for dir in std::fs::read_dir(&root).unwrap() {
        let dir = dir.unwrap().path();
        let source = dir.file_name().unwrap().to_string_lossy().into_owned();
        for file in std::fs::read_dir(&dir).unwrap() {
            let path = file.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let Some(n) = name.strip_prefix("record-").and_then(|s| s.strip_suffix(".bin")) else { continue };
            let n: u64 = n.parse().unwrap();
            let raw = std::fs::read(&path).unwrap();
            let theirs = mft::MftEntry::from_buffer(raw.clone(), n).unwrap();
            let mut ours = raw.clone();
            let header = record::parse(&mut ours).unwrap();
            assert_eq!(theirs.header.sequence, header.sequence);
            assert_eq!(theirs.header.hard_link_count, header.links);
            assert_eq!(theirs.header.flags.bits(), header.flags);
            assert_eq!(theirs.header.base_reference.entry, header.base.record());
            let their_attrs: Vec<_> = theirs.iter_attributes().collect::<Result<_, _>>().unwrap();
            let our_attrs: Vec<_> = record::attributes(&ours, &header).collect::<pg_volume::Result<_>>().unwrap();
            assert_eq!(their_attrs.len(), our_attrs.len(), "{source}: record {n}");
            for (t, o) in their_attrs.iter().zip(&our_attrs) {
                assert_eq!(t.header.type_code.clone() as u32, o.kind);
                let name: Vec<u16> = o.name.as_chunks::<2>().0.iter().map(|p| u16::from_le_bytes(*p)).collect();
                assert_eq!(t.header.name.to_string(), String::from_utf16(&name).unwrap());
                assert_eq!(t.header.instance, o.id);
                match (&t.header.residential_header, o.body) {
                    (ResidentialHeader::Resident(r), Body::Resident(v)) => {
                        assert_eq!(usize::try_from(r.data_size).unwrap(), v.len());
                        if let MftAttributeContent::AttrX30(f) = &t.data {
                            let ours = FileName::parse(v).unwrap();
                            assert_eq!(
                                (f.parent.entry, f.parent.sequence),
                                (ours.parent.record(), ours.parent.sequence())
                            );
                            assert_eq!(f.logical_size, ours.size);
                            assert_eq!(f.physical_size, ours.allocated);
                            assert_eq!(f.flags.bits(), ours.attributes);
                            assert_eq!(f.reparse_value, ours.reparse_or_ea);
                            assert_eq!(f.namespace as u8, ours.namespace);
                            assert_eq!(
                                f.name.to_string(),
                                String::from_utf16(&ours.units().collect::<Vec<_>>()).unwrap()
                            );
                            assert_eq!(ticks(f.created.as_nanosecond()), Some(ours.created));
                            assert_eq!(ticks(f.modified.as_nanosecond()), Some(ours.modified));
                        }
                    }
                    (
                        ResidentialHeader::NonResident(r),
                        Body::NonResident { start_vcn, last_vcn, pairs, allocated, size, initialized },
                    ) => {
                        assert_eq!((r.vnc_first, r.vnc_last), (start_vcn, last_vcn));
                        assert_eq!(
                            (r.allocated_length, r.file_size, r.valid_data_length),
                            (allocated, size, initialized)
                        );
                        let MftAttributeContent::DataRun(their_runs) = &t.data else {
                            panic!("a non-resident attribute's runs")
                        };
                        let our_runs = runs::decode(pairs, start_vcn).unwrap();
                        let theirs: Vec<_> = their_runs
                            .data_runs
                            .iter()
                            .map(|r| (r.lcn_length, (!matches!(r.run_type, RunType::Sparse)).then_some(r.lcn_offset)))
                            .collect();
                        let ours: Vec<_> = our_runs.iter().map(|r| (r.clusters, r.lcn)).collect();
                        assert_eq!(theirs, ours);
                    }
                    (t, o) => panic!("the forms differ: {t:?} and {o:?}"),
                }
            }
            records += 1;
        }
    }
    assert!(records >= 4, "the captures of C: and E:, two folders each");
}
