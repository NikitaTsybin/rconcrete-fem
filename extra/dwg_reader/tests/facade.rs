mod support;
use mini_fem_dwg_reader::{read_drawing, ErrorKind, Limits, PrimitiveRef};
#[test]
#[ignore = "requires pinned five-version public Line samples and independent DXF"]
fn common_entry_point_preserves_world_xyz_units_and_layer_names() {
    let records = support::records_file("Line.dxf");
    let expected = records
        .iter()
        .find(|r| r.kind == "LINE" && r.handle() == 0x1ca)
        .unwrap();
    for year in [2000, 2007, 2010, 2013, 2018] {
        let bytes = std::fs::read(support::path(&format!("Line-{year}.dwg"))).unwrap();
        let drawing = read_drawing(&bytes, &Limits::default()).unwrap();
        assert_eq!(drawing.lines.len(), 1);
        assert_eq!(drawing.header.units.insunits, 1);
        let layer = &drawing.layers[&drawing.lines[0].layer_handle];
        assert_eq!(layer.name.to_utf8().unwrap(), "0");
        let placed = drawing.modelspace_instances(&Limits::default()).unwrap();
        assert_eq!(placed.len(), 1);
        assert_eq!(placed[0].source, PrimitiveRef::Line(0));
        let endpoints = drawing.placed_line(&placed[0]).unwrap();
        support::point(endpoints[0], expected.point(10, [0.0; 3]));
        support::point(endpoints[1], expected.point(11, [0.0; 3]));
    }
    assert_eq!(
        read_drawing(b"AC1018", &Limits::default())
            .unwrap_err()
            .kind,
        ErrorKind::UnsupportedVersion
    );
    assert!(read_drawing(&[], &Limits::default()).is_err());
}
