use mini_fem_dwg_reader::{
    hatch_topology::{classify, BoundaryLimits, TopologyLimits},
    hatches::{BoundaryGeometry, Edge, HatchVertex},
    Affine3, ErrorKind, Limits, PrimitiveRef,
};
fn box_ring(a: f64, b: f64) -> Vec<[f64; 2]> {
    vec![[a, a], [b, a], [b, b], [a, b]]
}
#[test]
fn nested_holes_islands_styles_and_reversal_are_explicit() {
    let rings = vec![
        box_ring(0., 10.),
        box_ring(1., 9.),
        box_ring(2., 8.),
        box_ring(3., 7.),
    ];
    let t = classify(&rings, 0, &Default::default()).unwrap();
    assert_eq!(t.parents, vec![None, Some(0), Some(1), Some(2)]);
    assert_eq!(t.depths, vec![0, 1, 2, 3]);
    assert_eq!(t.regions.len(), 2);
    assert_eq!(t.regions[0].holes, vec![1]);
    assert_eq!(t.regions[1].outer, 2);
    assert_eq!(t.regions[1].holes, vec![3]);
    let t = classify(&rings, 1, &Default::default()).unwrap();
    assert_eq!(t.regions.len(), 1);
    assert_eq!(t.regions[0].holes, vec![1]);
    let t = classify(&rings, 2, &Default::default()).unwrap();
    assert_eq!(t.regions.len(), 1);
    assert!(t.regions[0].holes.is_empty());
    let mut reverse = rings.clone();
    for r in &mut reverse {
        r.reverse();
    }
    assert_eq!(
        classify(&reverse, 0, &Default::default()).unwrap(),
        classify(&rings, 0, &Default::default()).unwrap()
    );
    let disjoint = vec![box_ring(0., 10.), box_ring(20., 30.)];
    assert_eq!(
        classify(&disjoint, 0, &Default::default())
            .unwrap()
            .regions
            .len(),
        2
    );
}
#[test]
fn ambiguous_rings_and_resource_caps_never_produce_false_fills() {
    let overlap = vec![box_ring(0., 10.), box_ring(5., 15.)];
    assert!(classify(&overlap, 0, &Default::default()).is_err());
    let touch = vec![
        box_ring(0., 10.),
        vec![[10., 2.], [12., 2.], [12., 4.], [10., 4.]],
    ];
    assert!(classify(&touch, 0, &Default::default()).is_err());
    let bowtie = vec![vec![[0., 0.], [10., 10.], [0., 10.], [10., 0.]]];
    assert!(classify(&bowtie, 0, &Default::default()).is_err());
    let bad = vec![vec![[0., 0.], [f64::NAN, 0.], [1., 1.]]];
    assert!(classify(&bad, 0, &Default::default()).is_err());
    let rings = vec![box_ring(0., 10.), box_ring(1., 9.)];
    assert_eq!(
        classify(
            &rings,
            0,
            &TopologyLimits {
                max_rings: 1,
                ..Default::default()
            }
        )
        .unwrap_err()
        .kind,
        ErrorKind::LimitExceeded
    );
    assert_eq!(
        classify(
            &rings,
            0,
            &TopologyLimits {
                max_depth: 0,
                ..Default::default()
            }
        )
        .unwrap_err()
        .kind,
        ErrorKind::LimitExceeded
    );
    assert_eq!(
        classify(
            &rings,
            0,
            &TopologyLimits {
                max_intersection_tests: 1,
                ..Default::default()
            }
        )
        .unwrap_err()
        .kind,
        ErrorKind::LimitExceeded
    );
}
#[test]
#[ignore = "requires pinned public DWG_READER_FIXTURES"]
fn real_hatch_rings_are_bounded_and_multi_loop_topology_does_not_fill_holes() {
    let root = std::path::PathBuf::from(std::env::var_os("DWG_READER_FIXTURES").unwrap());
    for file in [
        "example_2000.dwg",
        "example-2007.dwg",
        "example-2018.dwg",
        "Dynblocks-2018.dwg",
    ] {
        let d = mini_fem_dwg_reader::read_drawing(
            &std::fs::read(root.join(file)).unwrap(),
            &Limits::default(),
        )
        .unwrap();
        for h in &d.hatches {
            let rings = h
                .boundary_rings(Affine3::IDENTITY, 1., &BoundaryLimits::default())
                .unwrap();
            assert_eq!(rings.len(), h.paths.len());
            let t = classify(&rings, h.style, &TopologyLimits::default()).unwrap();
            assert!(!t.regions.is_empty());
            if rings.len() > 1 && h.style == 0 {
                assert!(t.regions.iter().any(|r| !r.holes.is_empty()));
            }
            let cap = BoundaryLimits {
                max_points: 1,
                ..Default::default()
            };
            assert!(h.boundary_rings(Affine3::IDENTITY, 1., &cap).is_err());
        }
        assert!(
            d.modelspace_instances(&Limits::default())
                .unwrap()
                .iter()
                .any(|p| matches!(p.source, PrimitiveRef::Hatch(_)))
                || d.layers.values().any(|l| !l.visible())
        );
    }
}
#[test]
#[ignore = "requires pinned public DWG_READER_FIXTURES"]
fn hatch_ocs_units_affine_and_bad_edges_are_explicit() {
    let root = std::path::PathBuf::from(std::env::var_os("DWG_READER_FIXTURES").unwrap());
    let d = mini_fem_dwg_reader::read_drawing(
        &std::fs::read(root.join("example_2000.dwg")).unwrap(),
        &Limits::default(),
    )
    .unwrap();
    let mut h = d.hatches[0].clone();
    h.elevation = 3.;
    h.extrusion = [0., 0., -1.];
    h.paths.truncate(1);
    h.paths[0].geometry = BoundaryGeometry::Polyline {
        closed: true,
        bulges_present: false,
        vertices: vec![
            HatchVertex {
                point: [1., 2.],
                bulge: 0.,
            },
            HatchVertex {
                point: [4., 2.],
                bulge: 0.,
            },
            HatchVertex {
                point: [4., 5.],
                bulge: 0.,
            },
            HatchVertex {
                point: [1., 5.],
                bulge: 0.,
            },
        ],
    };
    let transform = Affine3 {
        rows: [[-2., 1., 0., 10.], [0., 3., 0., 20.], [0., 0., 1., 7.]],
    };
    let rings = h
        .boundary_rings(transform, 10., &Default::default())
        .unwrap();
    assert_eq!(rings[0][0], [140., 260.]);
    classify(&rings, 0, &Default::default()).unwrap();
    h.paths[0].geometry = BoundaryGeometry::Edges(vec![
        Edge::Line {
            start: [0., 0.],
            end: [1., 0.],
        },
        Edge::Line {
            start: [10., 0.],
            end: [10., 1.],
        },
    ]);
    assert!(h
        .boundary_rings(Affine3::IDENTITY, 1., &Default::default())
        .is_err());
}
