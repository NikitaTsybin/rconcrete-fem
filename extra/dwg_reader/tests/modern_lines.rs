mod support;
use mini_fem_dwg_reader::{read_modern_lines, EntitySpace, Limits};
#[test]
#[ignore = "requires pinned modern public DWG fixtures"]
fn modern_line_coordinates_and_handles_match_published_dxf() {
    let records = support::records_file("Line.dxf");
    let line = records
        .iter()
        .find(|r| r.kind == "LINE" && r.handle() == 0x1ca)
        .unwrap();
    for year in [2007, 2010, 2013, 2018] {
        let path = support::path(&format!("Line-{year}.dwg"));
        let bytes = std::fs::read(path).unwrap();
        let drawing = read_modern_lines(&bytes, &Limits::default()).unwrap();
        assert_eq!(drawing.lines.len(), 1, "{year}");
        let actual = &drawing.lines[0];
        assert_eq!(actual.handle, 0x1ca);
        assert_eq!(actual.layer_handle, 0x10);
        assert_eq!(actual.space, EntitySpace::Model);
        support::point(actual.start, line.point(10, [0.0; 3]));
        support::point(actual.end, line.point(11, [0.0; 3]));
        assert_eq!(actual.color_index, 256);
        assert!(!actual.invisible);
        assert_eq!(actual.thickness, 0.0);
        assert_eq!(actual.extrusion, [0.0, 0.0, 1.0]);
    }
}
