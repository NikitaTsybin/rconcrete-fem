mod support;
use mini_fem_dwg_reader::Units;
use std::collections::BTreeMap;

#[test]
fn unitless_is_not_millimeters_and_engineering_scales_are_explicit() {
    assert_eq!(Units { insunits: 0 }.millimeters_per_unit(), None);
    assert_eq!(Units { insunits: 99 }.millimeters_per_unit(), None);
    assert_eq!(Units { insunits: 4 }.millimeters_per_unit(), Some(1.0));
    assert_eq!(Units { insunits: 6 }.millimeters_per_unit(), Some(1000.0));
    assert_eq!(Units { insunits: 1 }.millimeters_per_unit(), Some(25.4));
}

#[test]
#[ignore = "requires public fixtures, DWG_READER_FIXTURES"]
fn layers_units_blocks_and_insert_fields_match_public_dxf() {
    let drawing = support::drawing();
    let records = support::records();
    let header = records
        .iter()
        .find(|r| r.kind == "SECTION" && r.text(2) == Some("HEADER"))
        .unwrap();
    let expected_units = header
        .fields
        .windows(2)
        .find(|p| p[0].0 == 9 && p[0].1 == "$INSUNITS")
        .unwrap()[1]
        .1
        .parse::<u16>()
        .unwrap();
    assert_eq!(drawing.header.units.insunits, expected_units);
    let layers: BTreeMap<_, _> = records
        .iter()
        .filter(|r| r.kind == "LAYER")
        .map(|r| (r.handle(), r))
        .collect();
    assert_eq!(layers.len(), drawing.layers.len());
    for (h, l) in &drawing.layers {
        let r = layers[h];
        assert_eq!(l.name.as_ascii(), r.text(2));
        assert_eq!(l.frozen(), r.number(70, 0.0) as u16 & 1 != 0);
        assert_eq!(l.locked(), r.number(70, 0.0) as u16 & 4 != 0);
        assert_eq!(l.off(), r.number(62, 7.0) < 0.0);
        support::close(f64::from(l.color_index).abs(), r.number(62, 7.0).abs());
        assert_eq!(l.plotting(), r.number(290, 1.0) != 0.0);
    }
    let blocks: BTreeMap<_, _> = records
        .iter()
        .filter(|r| r.kind == "BLOCK_RECORD")
        .map(|r| (r.handle(), r))
        .collect();
    assert_eq!(blocks.len(), drawing.blocks.len());
    let definitions: BTreeMap<_, _> = records
        .iter()
        .filter(|r| r.kind == "BLOCK")
        .map(|r| (r.text(2).unwrap(), r))
        .collect();
    for (h, b) in &drawing.blocks {
        let expected_name = blocks[h].text(2).unwrap();
        // Public DWG keeps the reserved paper-space name on several layouts;
        // its paired DXF gives extra layouts *Paper_Space0, *Paper_Space1.
        // Compare by handle, retain raw DWG names, do not guess aliases in reader.
        let raw_name = b.name.as_ascii().unwrap();
        if raw_name == "*Paper_Space"
            || (b.anonymous && raw_name.len() == 2 && raw_name.starts_with('*'))
        {
            let suffix = expected_name.strip_prefix(raw_name).unwrap();
            assert!(suffix.bytes().all(|b| b.is_ascii_digit()));
        } else {
            assert_eq!(b.name.as_ascii(), Some(expected_name));
        }
        let def = definitions[expected_name];
        support::point(b.base, def.point(10, [0.0; 3]));
        assert_eq!(b.anonymous, def.number(70, 0.0) as u16 & 1 != 0);
        assert_eq!(b.is_xref, def.number(70, 0.0) as u16 & 4 != 0);
        assert_eq!(b.overlaid, def.number(70, 0.0) as u16 & 8 != 0);
    }
    let model = drawing
        .blocks
        .values()
        .find(|b| {
            b.name
                .as_ascii()
                .unwrap()
                .eq_ignore_ascii_case("*Model_Space")
        })
        .unwrap();
    assert_eq!(drawing.header.modelspace_handle, model.handle);
    assert!(drawing.blocks[&drawing.header.paperspace_handle]
        .name
        .as_ascii()
        .unwrap()
        .eq_ignore_ascii_case("*Paper_Space"));
    let inserts: BTreeMap<_, _> = records
        .iter()
        .filter(|r| r.kind == "INSERT")
        .map(|r| (r.handle(), r))
        .collect();
    assert_eq!(drawing.inserts.len(), inserts.len());
    assert_eq!(inserts.len(), 10);
    for i in &drawing.inserts {
        let r = inserts[&i.info.handle];
        support::point(i.position, r.point(10, [0.0; 3]));
        support::point(
            i.scale,
            [r.number(41, 1.0), r.number(42, 1.0), r.number(43, 1.0)],
        );
        support::close(i.rotation, r.number(50, 0.0).to_radians());
        support::point(i.extrusion, r.point(210, [0.0, 0.0, 1.0]));
        assert_eq!(drawing.blocks[&i.block_handle].name.as_ascii(), r.text(2));
        assert_eq!(i.attributes.is_some(), r.number(66, 0.0) != 0.0);
    }
}
