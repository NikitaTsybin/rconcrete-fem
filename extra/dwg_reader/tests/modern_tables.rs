mod support;
use mini_fem_dwg_reader::{read_modern_primitives, AttributeReferences, Limits};
fn raw_name_matches(raw: &str, dxf: &str) -> bool {
    raw == dxf
        || (matches!(raw, "*Paper_Space" | "*D" | "*T")
            && dxf
                .strip_prefix(raw)
                .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())))
}
#[test]
#[ignore = "requires pinned modern DWG and independent DXF pairs"]
fn modern_block_and_insert_references_and_parameters_match_dxf() {
    let mut inserted = 0;
    let mut attributes = 0;
    for (stem, year) in ["Arc", "Polyline", "Polygon", "example"]
        .into_iter()
        .flat_map(|s| [2007, 2018].map(|y| (s, y)))
    {
        let bytes = std::fs::read(support::path(&format!("{stem}-{year}.dwg"))).unwrap();
        let drawing = read_modern_primitives(&bytes, &Limits::default())
            .unwrap_or_else(|e| panic!("{stem}: {e:?}"));
        let dxf_year = if stem == "example" { year } else { 2018 };
        let records = support::records_file(&format!("{stem}-{dxf_year}.dxf"));
        let blocks: Vec<_> = records
            .iter()
            .filter(|r| r.kind == "BLOCK_RECORD")
            .collect();
        assert_eq!(drawing.blocks.len(), blocks.len(), "{stem}");
        for r in blocks {
            let block = &drawing.blocks[&r.handle()];
            assert!(
                raw_name_matches(&block.name, r.text(2).unwrap()),
                "{stem} block {:X}: {:?} != {:?}",
                block.handle,
                block.name,
                r.text(2)
            );
            let begin = records
                .iter()
                .find(|v| {
                    v.kind == "BLOCK"
                        && v.text(330)
                            .is_some_and(|s| u64::from_str_radix(s, 16).unwrap() == block.handle)
                })
                .unwrap();
            support::point(block.base, begin.point(10, [0.0; 3]));
            assert_eq!(block.begin_entity, begin.handle());
            let flags = begin.number(70, 0.0) as u16;
            assert_eq!(block.anonymous, flags & 1 != 0);
            assert_eq!(block.has_attributes, flags & 2 != 0);
            assert_eq!(block.is_xref, flags & 4 != 0);
            assert_eq!(block.overlaid, flags & 8 != 0);
            if let Some(units) = r.text(70) {
                assert_eq!(block.insert_units, units.parse::<u16>().unwrap());
            }
        }
        let inserts: Vec<_> = records.iter().filter(|r| r.kind == "INSERT").collect();
        assert_eq!(drawing.inserts.len(), inserts.len(), "{stem}");
        for r in inserts {
            let insert = drawing
                .inserts
                .iter()
                .find(|i| i.info.handle == r.handle())
                .unwrap();
            support::point(insert.position, r.point(10, [0.0; 3]));
            support::point(
                insert.scale,
                [r.number(41, 1.0), r.number(42, 1.0), r.number(43, 1.0)],
            );
            support::point(insert.extrusion, r.point(210, [0.0, 0.0, 1.0]));
            support::close(insert.rotation, r.number(50, 0.0).to_radians());
            let block = &drawing.blocks[&insert.block_handle];
            assert!(
                raw_name_matches(&block.name, r.text(2).unwrap()),
                "INSERT block mismatch"
            );
            assert_eq!(insert.attributes.is_some(), r.number(66, 0.0) != 0.0);
            if let Some(AttributeReferences::Owned { handles, seqend }) = &insert.attributes {
                let attrs: Vec<_> = records
                    .iter()
                    .filter(|v| {
                        v.kind == "ATTRIB"
                            && v.text(330).is_some_and(|s| {
                                u64::from_str_radix(s, 16).unwrap() == insert.info.handle
                            })
                    })
                    .map(|v| v.handle())
                    .collect();
                assert_eq!(handles, &attrs);
                assert!(records
                    .iter()
                    .any(|v| v.kind == "SEQEND" && v.handle() == *seqend));
                attributes += handles.len();
            }
            inserted += 1;
        }
    }
    assert!(inserted > 0);
    println!("checked {inserted} INSERT and {attributes} owned attributes");
}
