use mini_fem_dwg_reader::{
    hatch_topology::{classify, pattern_segments, PatternLimits},
    hatches::{Pattern, PatternLine},
    ErrorKind,
};
fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<[f64; 2]> {
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}
fn pattern() -> Pattern {
    Pattern {
        angle: 1.234,
        scale: 99.,
        double_hatch: false,
        lines: vec![PatternLine {
            angle: 0.,
            origin: [0., 0.5],
            offset: [0., 1.],
            dashes: vec![],
        }],
    }
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-7, "{a} != {b}");
}
#[test]
fn clipped_pattern_lengths_equal_normal_outer_ignore_areas() {
    let rings = vec![
        rect(0., 0., 10., 10.),
        rect(3., 3., 7., 7.),
        rect(4., 4., 6., 6.),
    ];
    for (style, area) in [(0, 88.), (1, 84.), (2, 100.)] {
        let topology = classify(&rings, style, &Default::default()).unwrap();
        let segments =
            pattern_segments(&pattern(), &rings, &topology, &Default::default()).unwrap();
        let length: f64 = segments
            .iter()
            .map(|[a, b]| (a[0] - b[0]).hypot(a[1] - b[1]))
            .sum();
        near(length, area);
        for [a, b] in segments {
            near(a[1], b[1]);
            assert!(a[0] >= -1e-8 && b[0] <= 10. + 1e-8);
        }
    }
}
#[test]
fn tangent_offset_staggers_phase_and_holes_do_not_restart_dashes() {
    let rings = vec![rect(0., 0., 12., 2.), rect(3., 0.25, 5., 1.75)];
    let topology = classify(&rings, 0, &Default::default()).unwrap();
    let mut p = pattern();
    p.lines[0].dashes = vec![2., -1.];
    let segments = pattern_segments(&p, &rings, &topology, &Default::default()).unwrap();
    assert!(segments.contains(&[[6., 0.5], [8., 0.5]]));
    assert!(!segments
        .iter()
        .any(|[a, b]| a[1] == 0.5 && a[0] < 6. && b[0] > 5.));
    let rings = vec![rect(0., 0., 10., 2.)];
    let topology = classify(&rings, 0, &Default::default()).unwrap();
    p.lines[0].offset = [1., 1.];
    let segments = pattern_segments(&p, &rings, &topology, &Default::default()).unwrap();
    assert!(segments.contains(&[[0., 0.5], [2., 0.5]]));
    assert!(segments.contains(&[[1., 1.5], [3., 1.5]]));
    assert!(segments.contains(&[[4., 1.5], [6., 1.5]]));
}
#[test]
fn negative_cycles_and_zero_dash_dots_are_preserved() {
    let rings = vec![rect(-5., 0., 5., 1.)];
    let topology = classify(&rings, 0, &Default::default()).unwrap();
    let mut p = pattern();
    p.lines[0].dashes = vec![0., -2.];
    let segments = pattern_segments(&p, &rings, &topology, &Default::default()).unwrap();
    assert_eq!(
        segments,
        vec![
            [[-4., 0.5], [-4., 0.5]],
            [[-2., 0.5], [-2., 0.5]],
            [[0., 0.5], [0., 0.5]],
            [[2., 0.5], [2., 0.5]],
            [[4., 0.5], [4., 0.5]]
        ]
    );
    p.lines[0].dashes = vec![0.];
    assert_eq!(
        pattern_segments(&p, &rings, &topology, &Default::default())
            .unwrap_err()
            .kind,
        ErrorKind::UnsupportedFeature
    );
}
#[test]
fn explicit_family_angle_scale_and_density_are_never_modified() {
    let rings = vec![rect(0., 0., 10., 10.)];
    let topology = classify(&rings, 0, &Default::default()).unwrap();
    let p = pattern();
    let a = pattern_segments(&p, &rings, &topology, &Default::default()).unwrap();
    assert_eq!(a.len(), 10);
    assert_eq!(a[0], [[0., 0.5], [10., 0.5]]);
    let mut metadata = p.clone();
    metadata.angle = 2.;
    metadata.scale = 0.001;
    assert_eq!(
        a,
        pattern_segments(&metadata, &rings, &topology, &Default::default()).unwrap()
    );
    for limits in [
        PatternLimits {
            max_families: 0,
            ..Default::default()
        },
        PatternLimits {
            max_lines: 1,
            ..Default::default()
        },
        PatternLimits {
            max_segments: 1,
            ..Default::default()
        },
        PatternLimits {
            max_clip_tests: 1,
            ..Default::default()
        },
    ] {
        assert_eq!(
            pattern_segments(&p, &rings, &topology, &limits)
                .unwrap_err()
                .kind,
            ErrorKind::LimitExceeded
        );
    }
    let mut dashed = p.clone();
    dashed.lines[0].dashes = vec![1., -1.];
    assert_eq!(
        pattern_segments(
            &dashed,
            &rings,
            &topology,
            &PatternLimits {
                max_dash_events: 1,
                ..Default::default()
            }
        )
        .unwrap_err()
        .kind,
        ErrorKind::LimitExceeded
    );
    let mut dense = p.clone();
    dense.lines[0].offset = [0., 1e-10];
    assert_eq!(
        pattern_segments(&dense, &rings, &topology, &Default::default())
            .unwrap_err()
            .kind,
        ErrorKind::LimitExceeded
    );
    let mut doubled = p;
    doubled.double_hatch = true;
    assert_eq!(
        pattern_segments(&doubled, &rings, &topology, &Default::default())
            .unwrap_err()
            .kind,
        ErrorKind::UnsupportedFeature
    );
}
#[test]
#[ignore = "requires public DWG_READER_FIXTURES"]
fn real_rotated_scaled_pattern_uses_stored_ocs_families_once() {
    let root = std::path::PathBuf::from(std::env::var_os("DWG_READER_FIXTURES").unwrap());
    let d = mini_fem_dwg_reader::read_drawing(
        &std::fs::read(root.join("Dynblocks-2018.dwg")).unwrap(),
        &Default::default(),
    )
    .unwrap();
    let h = d.hatches.iter().find(|h| h.info.handle == 0x231).unwrap();
    let p = h.pattern.as_ref().unwrap();
    near(p.angle, std::f64::consts::FRAC_PI_4);
    near(p.scale, 10.);
    near(p.lines[0].angle, std::f64::consts::FRAC_PI_2);
    let rings = h.boundary_rings_ocs(&Default::default()).unwrap();
    let topology = classify(&rings, h.style, &Default::default()).unwrap();
    let segments = h
        .pattern_segments(&rings, &topology, &Default::default())
        .unwrap();
    assert!(!segments.is_empty());
    let mut xs = Vec::new();
    for [a, b] in segments {
        near(a[0], b[0]);
        xs.push(a[0]);
    }
    xs.sort_by(f64::total_cmp);
    xs.dedup_by(|a, b| (*a - *b).abs() < 1e-7);
    assert!(xs.len() > 1);
    for x in xs.windows(2) {
        near((x[1] - x[0]) / 1.25, ((x[1] - x[0]) / 1.25).round());
    }
}
