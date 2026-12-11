mod support;
use mini_fem_dwg_reader::{read_modern_primitives, Limits};
fn variable(r: &support::Record, name: &str, code: i32, default: f64) -> f64 {
    let i = r
        .fields
        .iter()
        .position(|(c, s)| *c == 9 && s == name)
        .unwrap();
    r.fields[i + 1..]
        .iter()
        .take_while(|(c, _)| *c != 9)
        .find(|(c, _)| *c == code)
        .map_or(default, |(_, s)| s.parse().unwrap())
}
#[test]
#[ignore = "requires pinned modern DWG and independent DXF header fixtures"]
fn modern_header_units_roots_and_extents_match_dxf() {
    for (dwg, dxf) in [
        ("Line-2007.dwg", "Line.dxf"),
        ("Line-2010.dwg", "Line.dxf"),
        ("Line-2013.dwg", "Line.dxf"),
        ("Line-2018.dwg", "Line.dxf"),
        ("example-2018.dwg", "example-2018.dxf"),
    ] {
        let data = read_modern_primitives(
            &std::fs::read(support::path(dwg)).unwrap(),
            &Limits::default(),
        )
        .unwrap();
        let records = support::records_file(dxf);
        let r = records
            .iter()
            .find(|r| r.kind == "SECTION" && r.text(2) == Some("HEADER"))
            .unwrap();
        let h = &data.header.unwrap().variables;
        assert_eq!(
            h.units.insunits,
            variable(r, "$INSUNITS", 70, 0.0) as u16,
            "{dwg}"
        );
        assert_eq!(
            h.linear_format,
            variable(r, "$LUNITS", 70, 2.0) as u16,
            "{dwg}"
        );
        assert_eq!(
            h.angular_format,
            variable(r, "$AUNITS", 70, 0.0) as u16,
            "{dwg}"
        );
        let model = records
            .iter()
            .find(|r| r.kind == "BLOCK_RECORD" && r.text(2) == Some("*Model_Space"))
            .unwrap();
        let paper = records
            .iter()
            .find(|r| r.kind == "BLOCK_RECORD" && r.text(2) == Some("*Paper_Space"))
            .unwrap();
        assert_eq!(h.modelspace_handle, model.handle(), "{dwg}");
        assert_eq!(h.paperspace_handle, paper.handle(), "{dwg}");
        // Cached EXTMIN/MAX differ even for paired saves. Compare their raw
        // DWG values to the independent decoder API golden, not recomputed DXF.
        for (name, actual) in [
            ("$INSBASE", h.model_insbase),
            ("$EXTMIN", h.model_extmin),
            ("$EXTMAX", h.model_extmax),
        ] {
            if name != "$INSBASE" {
                continue;
            }
            for (i, a) in actual.into_iter().enumerate() {
                support::close(a, variable(r, name, 10 + 10 * i as i32, 0.0));
            }
        }
        let row = include_str!("data/modern_header.tsv")
            .lines()
            .filter(|s| !s.starts_with('#'))
            .find(|s| s.split('\t').next() == Some(dwg))
            .unwrap();
        let fields: Vec<_> = row.split('\t').collect();
        assert_eq!(h.units.insunits, fields[1].parse::<u16>().unwrap());
        for (a, expected) in h
            .model_extmin
            .into_iter()
            .chain(h.model_extmax)
            .zip(&fields[2..])
        {
            support::close(a, expected.parse().unwrap());
        }
    }
}
