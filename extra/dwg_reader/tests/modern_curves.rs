mod support;
use mini_fem_dwg_reader::{read_modern_primitives, Limits};

#[test]
#[ignore = "requires pinned R2018 curve DWG and published paired DXF fixtures"]
fn modern_arc_circle_and_polyline_fields_match_published_dxf() {
    let mut totals = [0; 3];
    for (stem, year) in ["Arc", "circle", "Polyline", "Polygon"]
        .into_iter()
        .flat_map(|s| [2007, 2010, 2013, 2018].map(|year| (s, year)))
        .chain([("example", 2007), ("example", 2018)])
    {
        let bytes = std::fs::read(support::path(&format!("{stem}-{year}.dwg"))).unwrap();
        let drawing = read_modern_primitives(&bytes, &Limits::default())
            .unwrap_or_else(|e| panic!("{stem}-{year}:{e:?}"));
        let dxf_year = if stem == "example" && year == 2007 {
            2007
        } else {
            2018
        };
        let records = support::records_file(&format!("{stem}-{dxf_year}.dxf"));
        assert_eq!(
            drawing.lines.len(),
            records.iter().filter(|r| r.kind == "LINE").count()
        );
        for l in &drawing.lines {
            let r = records
                .iter()
                .find(|r| r.kind == "LINE" && r.handle() == l.handle)
                .unwrap();
            support::point(l.start, r.point(10, [0.0; 3]));
            support::point(l.end, r.point(11, [0.0; 3]));
            if let Some(color) = r.text(420) {
                assert_eq!(
                    l.true_color.unwrap() & 0x00ff_ffff,
                    color.parse::<u32>().unwrap()
                );
            }
        }
        let expected_layers: Vec<_> = records.iter().filter(|r| r.kind == "LAYER").collect();
        assert_eq!(drawing.layers.len(), expected_layers.len());
        for r in expected_layers {
            let layer = &drawing.layers[&r.handle()];
            assert_eq!(layer.name, r.text(2).unwrap());
            assert_eq!(layer.frozen(), r.number(70, 0.0) as u16 & 1 != 0);
            assert_eq!(layer.locked(), r.number(70, 0.0) as u16 & 4 != 0);
            assert_eq!(layer.off(), r.number(62, 7.0) < 0.0);
            assert_eq!(layer.color.value >> 24, 0xc3);
            assert_eq!(layer.color.value & 0xffff, r.number(62, 7.0).abs() as u32);
        }
        assert_eq!(
            drawing.arcs.len(),
            records.iter().filter(|r| r.kind == "ARC").count()
        );
        assert_eq!(
            drawing.circles.len(),
            records.iter().filter(|r| r.kind == "CIRCLE").count()
        );
        assert_eq!(
            drawing.polylines.len(),
            records.iter().filter(|r| r.kind == "LWPOLYLINE").count()
        );
        for arc in &drawing.arcs {
            let r = records
                .iter()
                .find(|r| r.kind == "ARC" && r.handle() == arc.circle.info.handle)
                .unwrap();
            support::point(arc.circle.center, r.point(10, [0.0; 3]));
            support::close(arc.circle.radius, r.number(40, 0.0));
            support::close(arc.start_angle, r.number(50, 0.0).to_radians());
            support::close(arc.end_angle, r.number(51, 0.0).to_radians());
            support::point(arc.circle.extrusion, r.point(210, [0.0, 0.0, 1.0]));
            assert!(arc.start_point().is_ok() && arc.end_point().is_ok());
            totals[0] += 1;
        }
        for circle in &drawing.circles {
            let r = records
                .iter()
                .find(|r| r.kind == "CIRCLE" && r.handle() == circle.info.handle)
                .unwrap();
            support::point(circle.center, r.point(10, [0.0; 3]));
            support::close(circle.radius, r.number(40, 0.0));
            support::point(circle.extrusion, r.point(210, [0.0, 0.0, 1.0]));
            totals[1] += 1;
        }
        for poly in &drawing.polylines {
            let r = records
                .iter()
                .find(|r| r.kind == "LWPOLYLINE" && r.handle() == poly.info.handle)
                .unwrap();
            let xs: Vec<_> = r
                .fields
                .iter()
                .filter(|(c, _)| *c == 10)
                .map(|(_, v)| v.parse::<f64>().unwrap())
                .collect();
            let ys: Vec<_> = r
                .fields
                .iter()
                .filter(|(c, _)| *c == 20)
                .map(|(_, v)| v.parse::<f64>().unwrap())
                .collect();
            assert_eq!(poly.vertices.len(), xs.len());
            for (v, (x, y)) in poly.vertices.iter().zip(xs.into_iter().zip(ys)) {
                support::close(v.point[0], x);
                support::close(v.point[1], y);
            }
            let mut expected: Vec<(f64, f64, f64, Option<u32>)> = Vec::new();
            for (code, value) in &r.fields {
                if *code == 10 {
                    expected.push((0.0, poly.constant_width, poly.constant_width, None));
                }
                if let Some(v) = expected.last_mut() {
                    match code {
                        42 => v.0 = value.parse().unwrap(),
                        40 => v.1 = value.parse().unwrap(),
                        41 => v.2 = value.parse().unwrap(),
                        91 => v.3 = Some(value.parse().unwrap()),
                        _ => {}
                    }
                }
            }
            for (v, (bulge, start, end, id)) in poly.vertices.iter().zip(expected) {
                support::close(v.bulge, bulge);
                support::close(v.start_width, start);
                support::close(v.end_width, end);
                if id.is_some() {
                    assert_eq!(v.vertex_id, id);
                }
            }
            assert_eq!(poly.closed(), r.number(70, 0.0) as u16 & 1 != 0);
            support::close(poly.constant_width, r.number(43, 0.0));
            support::close(poly.elevation, r.number(38, 0.0));
            support::point(poly.extrusion, r.point(210, [0.0, 0.0, 1.0]));
            for i in 0..poly.segment_count() {
                assert!(poly.segment(i).is_ok());
            }
            totals[2] += 1;
        }
    }
    assert!(totals.iter().all(|n| *n > 0), "{totals:?}");
    println!("checked ARC/CIRCLE/LWPOLYLINE counts {totals:?}");
}
