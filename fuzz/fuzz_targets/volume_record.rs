#![no_main]
// The NTFS file record parser (pg-volume) on arbitrary bytes, as the MFT read's record sweep runs it: the fixups, the
// header, every attribute, and the values the sweep reads (the names, the security ID, the reparse tag, the attribute
// list, the run lists); and the boot sector and `$SDS` parsers on the same bytes.
use libfuzzer_sys::fuzz_target;
use pg_volume::record::{self, Body, FileName};
use pg_volume::{boot, runs, sds};

fuzz_target!(|data: &[u8]| {
    let _ = boot::parse(data);
    let _ = sds::block_entries(data, 0);
    let mut rec = data.to_vec();
    let Ok(header) = record::parse(&mut rec) else { return };
    for attribute in record::attributes(&rec, &header) {
        let Ok(a) = attribute else { break };
        match (a.kind, a.body) {
            (record::FILE_NAME, Body::Resident(v)) => {
                if let Ok(name) = FileName::parse(v) {
                    let _ = name.units().count();
                }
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
});
