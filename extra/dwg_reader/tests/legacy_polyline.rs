mod support;
use mini_fem_dwg_reader::{EntitySpace, PolylineSegment, PrimitiveRef};
use std::collections::BTreeMap;

#[test]
#[ignore = "requires pinned modern PolyLine3D DWG and public source DXF"]
fn modern_counted_polyline_vertices_preserve_dxf_order_and_coordinates() {
    let records = support::records_file("PolyLine3D.dxf");
    let source = records
        .iter()
        .position(|r| r.kind == "POLYLINE" && r.number(70, 0.0) as u16 & 8 != 0)
        .unwrap();
    let header = &records[source];
    let verts: Vec<_> = records[source + 1..]
        .iter()
        .take_while(|r| r.kind != "SEQEND")
        .filter(|r| r.kind == "VERTEX")
        .collect();
    for year in [2007, 2010, 2013, 2018] {
        let bytes = std::fs::read(support::path(&format!("PolyLine3D-{year}.dwg"))).unwrap();
        let raw = mini_fem_dwg_reader::read_modern_primitives(&bytes, &Default::default()).unwrap();
        let drawing = raw.into_drawing().unwrap();
        let polys: Vec<_> = drawing
            .legacy_polylines
            .iter()
            .filter(|p| p.is_3d)
            .collect();
        assert_eq!(polys.len(), 1);
        let poly = polys[0];
        let poly_index = drawing
            .legacy_polylines
            .iter()
            .position(|p| p.info.handle == poly.info.handle)
            .unwrap();
        assert_eq!(poly.info.handle, header.handle());
        assert!(poly.counted_vertices);
        assert_eq!(poly.vertex_handles.len(), verts.len());
        assert_eq!(poly.closed(), header.number(70, 0.0) as u16 & 1 != 0);
        for (i, (handle, r)) in poly.vertex_handles.iter().zip(&verts).enumerate() {
            assert_eq!(*handle, r.handle());
            let v = &drawing.vertices[handle];
            assert!(v.is_3d);
            assert_eq!(v.info.space, EntitySpace::OwnedBy(poly.info.handle));
            support::point(v.point, r.point(10, [0.0; 3]));
            support::point(
                drawing.legacy_world_vertex(poly_index, i).unwrap(),
                r.point(10, [0.0; 3]),
            );
        }
        let placed = drawing.modelspace_instances(&Default::default()).unwrap();
        assert!(placed.iter().any(|p| p.source_handle == poly.info.handle));
    }
}

#[test]
#[ignore = "requires PolyLine2D/3D public fixture pairs"]
fn legacy_2d_3d_order_coordinates_widths_bulges_and_owner_match_dxf() {
    let mut total = 0;
    for stem in ["PolyLine2D", "PolyLine3D"] {
        let drawing = support::drawing_file(&format!("{stem}.dwg"));
        let records = support::records_file(&format!("{stem}.dxf"));
        let header = records
            .iter()
            .find(|r| r.kind == "SECTION" && r.text(2) == Some("HEADER"))
            .unwrap();
        let units = header
            .fields
            .windows(2)
            .find(|p| p[0].0 == 9 && p[0].1 == "$INSUNITS")
            .unwrap()[1]
            .1
            .parse::<u16>()
            .unwrap();
        assert_eq!(drawing.header.units.insunits, units);
        let model = records
            .iter()
            .find(|r| r.kind == "BLOCK_RECORD" && r.text(2) == Some("*Model_Space"))
            .unwrap();
        assert_eq!(drawing.header.modelspace_handle, model.handle());
        let mut polys: BTreeMap<u64, (&support::Record, Vec<&support::Record>)> = BTreeMap::new();
        let mut active = None;
        for record in &records {
            match record.kind.as_str() {
                "POLYLINE" => {
                    active = Some(record.handle());
                    polys.insert(record.handle(), (record, Vec::new()));
                }
                "VERTEX" => {
                    if let Some(h) = active {
                        polys.get_mut(&h).unwrap().1.push(record);
                    }
                }
                "SEQEND" => active = None,
                _ => {}
            }
        }
        assert!(!polys.is_empty());
        assert_eq!(drawing.legacy_polylines.len(), polys.len());
        for (index, p) in drawing.legacy_polylines.iter().enumerate() {
            let (record, vertices) = &polys[&p.info.handle];
            total += vertices.len();
            assert_eq!(p.vertex_handles.len(), vertices.len());
            assert_eq!(p.closed(), record.number(70, 0.0) as u16 & 1 != 0);
            assert_eq!(p.is_3d, record.number(70, 0.0) as u16 & 8 != 0);
            support::close(p.elevation, record.number(30, 0.0));
            support::close(p.thickness, record.number(39, 0.0));
            support::point(p.extrusion, record.point(210, [0.0, 0.0, 1.0]));
            for (i, v) in vertices.iter().enumerate() {
                let raw = &drawing.vertices[&p.vertex_handles[i]];
                assert_eq!(raw.info.handle, v.handle());
                assert_eq!(raw.info.space, EntitySpace::OwnedBy(p.info.handle));
                support::point(raw.point, v.point(10, [0.0; 3]));
                support::close(raw.bulge, v.number(42, 0.0));
                support::close(raw.start_width, v.number(40, record.number(40, 0.0)));
                support::close(raw.end_width, v.number(41, record.number(41, 0.0)));
                if p.is_3d {
                    support::point(drawing.legacy_world_vertex(index, i).unwrap(), raw.point);
                }
            }
            if !p.fitted() {
                for i in 0..p.segment_count() {
                    match drawing.legacy_segment(index, i).unwrap() {
                        PolylineSegment::Line { start, end } => {
                            support::point(start, drawing.legacy_world_vertex(index, i).unwrap());
                            support::point(
                                end,
                                drawing
                                    .legacy_world_vertex(index, (i + 1) % p.vertex_handles.len())
                                    .unwrap(),
                            );
                        }
                        PolylineSegment::Arc { .. } => {}
                    }
                }
            }
        }
        let instances = drawing.modelspace_instances(&Default::default()).unwrap();
        if stem == "PolyLine3D" {
            assert!(instances
                .iter()
                .any(|p| matches!(p.source, PrimitiveRef::LegacyPolyline(_))));
        } else {
            // This real fixture's 2D polylines are unused arrowhead block defs,
            // not modelspace objects. Preserve them without displaying them.
            assert!(drawing.legacy_polylines.iter().all(|p|matches!(p.info.space,EntitySpace::OwnedBy(h) if h!=drawing.header.modelspace_handle)));
            assert!(!instances
                .iter()
                .any(|p| matches!(p.source, PrimitiveRef::LegacyPolyline(_))));
        }
    }
    assert!(total >= 8);
}
