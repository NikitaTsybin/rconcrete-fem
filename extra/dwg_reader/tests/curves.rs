mod support;
use mini_fem_dwg_reader::{
    geometry::{bulge_arc, Ocs},
    PolylineSegment,
};
use std::collections::BTreeMap;

#[test]
fn ocs_axes_and_bulge_orientation_are_analytical() {
    support::point(
        Ocs::new([0.0, 0.0, 1.0])
            .unwrap()
            .to_world([2.0, 3.0, 4.0])
            .unwrap(),
        [2.0, 3.0, 4.0],
    );
    support::point(
        Ocs::new([0.0, 0.0, -1.0])
            .unwrap()
            .to_world([2.0, 3.0, 4.0])
            .unwrap(),
        [-2.0, 3.0, -4.0],
    );
    support::point(
        Ocs::new([0.0, 1.0, 0.0])
            .unwrap()
            .to_world([2.0, 3.0, 4.0])
            .unwrap(),
        [-2.0, 4.0, 3.0],
    );
    let q = 0.5f64.sqrt();
    support::point(
        Ocs::new([0.0, q, q])
            .unwrap()
            .to_world([2.0, 3.0, 4.0])
            .unwrap(),
        [-2.0, q, 7.0 * q],
    );
    assert!(Ocs::new([0.0; 3]).is_err());
    for bulge in [1.0, -1.0] {
        let a = bulge_arc([0.0, 0.0], [2.0, 0.0], bulge).unwrap().unwrap();
        support::point([a.center[0], a.center[1], a.radius], [1.0, 0.0, 1.0]);
        support::close(a.sweep, bulge * std::f64::consts::PI);
    }
    let a = bulge_arc([1.0, 0.0], [0.0, 1.0], (std::f64::consts::PI / 8.0).tan())
        .unwrap()
        .unwrap();
    support::point([a.center[0], a.center[1], a.radius], [0.0, 0.0, 1.0]);
    assert!(bulge_arc([1.0, 1.0], [1.0, 1.0], 1.0).is_err());
    assert!(bulge_arc([1.0, 0.0], [0.0, 1.0], 0.0).unwrap().is_none());
}

#[test]
#[ignore = "requires public fixture, DWG_READER_FIXTURES"]
fn all_arc_circle_and_lwpolyline_fields_match_public_dxf() {
    let drawing = support::drawing();
    let records = support::records();
    let arcs: BTreeMap<_, _> = records
        .iter()
        .filter(|r| r.kind == "ARC")
        .map(|r| (r.handle(), r))
        .collect();
    let circles: BTreeMap<_, _> = records
        .iter()
        .filter(|r| r.kind == "CIRCLE")
        .map(|r| (r.handle(), r))
        .collect();
    let polylines: BTreeMap<_, _> = records
        .iter()
        .filter(|r| r.kind == "LWPOLYLINE")
        .map(|r| (r.handle(), r))
        .collect();
    assert_eq!(
        (
            drawing.arcs.len(),
            drawing.circles.len(),
            drawing.polylines.len()
        ),
        (5, 1, 11)
    );
    assert_eq!((arcs.len(), circles.len(), polylines.len()), (5, 1, 11));
    for circle in drawing
        .circles
        .iter()
        .chain(drawing.arcs.iter().map(|a| &a.circle))
    {
        let r = circles
            .get(&circle.info.handle)
            .or_else(|| arcs.get(&circle.info.handle))
            .unwrap();
        support::point(circle.center, r.point(10, [0.0; 3]));
        support::point(circle.extrusion, r.point(210, [0.0, 0.0, 1.0]));
        support::close(circle.radius, r.number(40, 0.0));
        support::close(circle.thickness, r.number(39, 0.0));
    }
    for arc in &drawing.arcs {
        let r = arcs[&arc.circle.info.handle];
        support::close(arc.start_angle, r.number(50, 0.0).to_radians());
        support::close(arc.end_angle, r.number(51, 0.0).to_radians());
        support::point(
            arc.start_point().unwrap(),
            arc.circle
                .world_point(r.number(50, 0.0).to_radians())
                .unwrap(),
        );
    }
    let mut signs = [false; 2];
    let mut points = 0;
    for poly in &drawing.polylines {
        let r = polylines[&poly.info.handle];
        let mut vertices: Vec<([f64; 2], f64, f64, f64)> = Vec::new();
        for (c, s) in &r.fields {
            let default = r.number(43, 0.0);
            if *c == 10 {
                vertices.push(([s.parse().unwrap(), 0.0], 0.0, default, default));
            } else if let Some(v) = vertices.last_mut() {
                match c {
                    20 => v.0[1] = s.parse().unwrap(),
                    42 => v.1 = s.parse().unwrap(),
                    40 => v.2 = s.parse().unwrap(),
                    41 => v.3 = s.parse().unwrap(),
                    _ => {}
                }
            }
        }
        assert_eq!(poly.vertices.len(), r.number(90, 0.0) as usize);
        assert_eq!(poly.vertices.len(), vertices.len());
        assert_eq!(poly.closed(), r.number(70, 0.0) as u16 & 1 != 0);
        assert_eq!(poly.plinegen(), r.number(70, 0.0) as u16 & 128 != 0);
        support::close(poly.elevation, r.number(38, 0.0));
        support::close(poly.thickness, r.number(39, 0.0));
        support::point(poly.extrusion, r.point(210, [0.0, 0.0, 1.0]));
        for (v, e) in poly.vertices.iter().zip(vertices) {
            points += 1;
            support::close(v.point[0], e.0[0]);
            support::close(v.point[1], e.0[1]);
            support::close(v.bulge, e.1);
            support::close(v.start_width, e.2);
            support::close(v.end_width, e.3);
            if v.bulge < 0.0 {
                signs[0] = true;
            }
            if v.bulge > 0.0 {
                signs[1] = true;
            }
        }
        for i in 0..poly.segment_count() {
            if let PolylineSegment::Arc {
                center,
                radius,
                ocs,
                start_angle,
                sweep,
            } = poly.segment(i).unwrap()
            {
                for (angle, index) in [
                    (start_angle, i),
                    (start_angle + sweep, (i + 1) % poly.vertices.len()),
                ] {
                    let p = std::array::from_fn(|j| {
                        center[j] + radius * (ocs.x[j] * angle.cos() + ocs.y[j] * angle.sin())
                    });
                    support::point(p, poly.world_vertex(index).unwrap());
                }
            }
        }
    }
    assert!(points > 1000);
    assert_eq!(signs, [true, true]);
}

#[test]
#[ignore = "requires public fixture, DWG_READER_FIXTURES"]
fn aggregate_vertex_limit_is_checked_before_polyline_allocation() {
    let bytes = std::fs::read(support::path("example_2000.dwg")).unwrap();
    let limits = mini_fem_dwg_reader::Limits {
        max_vertices: 1,
        ..Default::default()
    };
    assert_eq!(
        mini_fem_dwg_reader::read(&bytes, &limits).unwrap_err().kind,
        mini_fem_dwg_reader::ErrorKind::LimitExceeded
    );
}
