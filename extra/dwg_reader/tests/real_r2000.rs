//! External public binary fixture, not redistributed in this crate.
//! Source and SHA256 are recorded in README; DWG_READER_FIXTURES points to it.
use mini_fem_dwg_reader::{read, EntitySpace, ErrorKind, Limits};
use std::collections::BTreeMap;

fn fixture() -> Vec<u8> {
    let dir = std::env::var_os("DWG_READER_FIXTURES").expect("set DWG_READER_FIXTURES; see README");
    std::fs::read(std::path::Path::new(&dir).join("Line-2000.dwg")).expect("public R2000 Line.dwg")
}

fn fixture_path(name: &str) -> std::path::PathBuf {
    std::path::Path::new(&std::env::var_os("DWG_READER_FIXTURES").expect("fixture directory"))
        .join(name)
}

#[test]
#[ignore = "requires downloaded public fixture, DWG_READER_FIXTURES"]
fn multipage_map_matches_all_published_dxf_lines() {
    let drawing = read(
        &std::fs::read(fixture_path("example_2000.dwg")).unwrap(),
        &Limits::default(),
    )
    .unwrap();
    let dxf_bytes = std::fs::read(fixture_path("example_2000.dxf")).unwrap();
    // Names may be in a legacy code page; LINE numeric fields/handles are ASCII.
    let dxf = String::from_utf8_lossy(&dxf_bytes);
    // An oracle extractor only: public ASCII DXF LINE records, keyed by handle.
    // No DWG reader, common bit code, or converted output of this crate is used.
    let rows: Vec<_> = dxf.lines().collect();
    assert_eq!(rows.len() % 2, 0);
    let mut expected = BTreeMap::new();
    let mut record: Vec<(i32, &str)> = Vec::new();
    let mut capture = |record: &[(i32, &str)]| {
        if record.first() != Some(&(0, "LINE")) {
            return;
        }
        let field = |code| {
            record
                .iter()
                .find(|(c, _)| *c == code)
                .map(|(_, s)| *s)
                .unwrap()
        };
        let handle = u64::from_str_radix(field(5), 16).unwrap();
        let point = |base| {
            [
                field(base).parse::<f64>().unwrap(),
                field(base + 10).parse().unwrap(),
                field(base + 20).parse().unwrap(),
            ]
        };
        assert!(expected.insert(handle, (point(10), point(11))).is_none());
    };
    for pair in rows.chunks_exact(2) {
        let code = pair[0].trim().parse().unwrap();
        let value = pair[1].trim();
        if code == 0 {
            capture(&record);
            record.clear();
        }
        record.push((code, value));
    }
    capture(&record);
    assert_eq!(drawing.object_count, 750);
    assert_eq!(expected.len(), 68);
    assert_eq!(drawing.lines.len(), expected.len());
    for line in &drawing.lines {
        let (start, end) = expected
            .remove(&line.handle)
            .expect("DWG line handle in independent DXF");
        for (actual, want) in line
            .start
            .into_iter()
            .chain(line.end)
            .zip(start.into_iter().chain(end))
        {
            assert!(
                (actual - want).abs() <= 1e-9 * want.abs().max(1.0),
                "handle {}: {actual} vs {want}",
                line.handle
            );
        }
    }
    assert!(expected.is_empty());
    assert!(drawing
        .lines
        .iter()
        .any(|line| matches!(line.space, EntitySpace::OwnedBy(_))));
}

#[test]
#[ignore = "requires downloaded public fixture, DWG_READER_FIXTURES"]
fn autocad_line_coordinates_and_identity() {
    let drawing = read(&fixture(), &Limits::default()).expect("actual R2000 decoding");
    assert_eq!(drawing.lines.len(), 1);
    let line = &drawing.lines[0];
    assert_eq!(line.handle, 0x1ca);
    assert_eq!(line.space, EntitySpace::Model);
    assert!(!line.invisible);
    // AutoCAD COM dump dated 2014-06-18, rounded published decimal values.
    for (actual, expected) in line
        .start
        .into_iter()
        .zip([21.6078, 2.81192, 0.0])
        .chain(line.end.into_iter().zip([11.0307, 16.6375, 0.0]))
    {
        assert!(
            (actual - expected).abs() < 0.00005,
            "actual {actual}, expected {expected}"
        );
    }
    assert_eq!(line.extrusion, [0.0, 0.0, 1.0]);
    assert_eq!(line.thickness, 0.0);
    assert_eq!(line.layer_handle, 0x10);
    // Independent ASCII DXF of the same public sample saved as R2007.
    // Handle 1CA, full published decimals (Line.dxf), not reader output.
    for (actual, expected) in line
        .start
        .into_iter()
        .zip([21.60776672302099, 2.811923503435004, 0.0])
        .chain(
            line.end
                .into_iter()
                .zip([11.03073729285442, 16.63754473799147, 0.0]),
        )
    {
        assert!(
            (actual - expected).abs() < 1e-11,
            "DXF expected {expected}, actual {actual}"
        );
    }
}

#[test]
#[ignore = "requires downloaded public fixture, DWG_READER_FIXTURES"]
fn corruption_and_resource_limits_are_errors() {
    let bytes = fixture();
    for n in [0, 5, 6, 25, 64, 128, bytes.len() / 2] {
        assert!(read(&bytes[..n], &Limits::default()).is_err());
    }
    let mut bad = bytes.clone();
    bad[12] ^= 1;
    assert_eq!(
        read(&bad, &Limits::default()).unwrap_err().kind,
        ErrorKind::InvalidChecksum
    );
    let map = read(&bytes, &Limits::default())
        .unwrap()
        .sections
        .into_iter()
        .find(|s| s.id == 2)
        .unwrap();
    let mut bad = bytes.clone();
    bad[map.offset + 3] ^= 1;
    assert_eq!(
        read(&bad, &Limits::default()).unwrap_err().kind,
        ErrorKind::InvalidChecksum
    );
    let limits = Limits {
        max_objects: 0,
        ..Limits::default()
    };
    assert_eq!(
        read(&bytes, &limits).unwrap_err().kind,
        ErrorKind::LimitExceeded
    );
    let limits = Limits {
        max_object_bytes: 1,
        ..Limits::default()
    };
    assert_eq!(
        read(&bytes, &limits).unwrap_err().kind,
        ErrorKind::LimitExceeded
    );
}
