use mini_fem_dwg_reader::{
    ellipses::{read_ellipses, Ellipse},
    Affine3, EntityInfo, EntitySpace, Limits,
};
fn near(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-9 * b.abs().max(1.), "{a} != {b}");
}
fn point(a: [f64; 3], b: [f64; 3]) {
    for i in 0..3 {
        near(a[i], b[i]);
    }
}
#[test]
#[ignore = "requires pinned DWG_READER_FIXTURES"]
fn real_ellipse_fields_and_analytic_points_match_paired_dxf() {
    let root = std::path::PathBuf::from(std::env::var_os("DWG_READER_FIXTURES").unwrap());
    for filename in [
        "example_2000.dwg",
        "example-2007.dwg",
        "example-2018.dwg",
        "Dynblocks-2018.dwg",
    ] {
        let bytes = std::fs::read(root.join(filename)).unwrap();
        let d = read_ellipses(&bytes, &Limits::default()).unwrap();
        println!("{filename}: ellipses{}", d.ellipses.len());
        let mut matched = 0;
        let mut missing = 0;
        for line in include_str!("data/ellipse_golden.tsv")
            .lines()
            .filter(|s| !s.starts_with('#'))
        {
            let f: Vec<_> = line.split('\t').collect();
            if f[0] != filename {
                continue;
            }
            let handle = u64::from_str_radix(f[1], 16).unwrap();
            let Some(e) = d.ellipses.iter().find(|e| e.info.handle == handle) else {
                missing += 1;
                continue;
            };
            let n: Vec<f64> = f[3..].iter().map(|v| v.parse().unwrap()).collect();
            assert_eq!(e.info.layer_handle, u64::from_str_radix(f[2], 16).unwrap());
            for (a, b) in e
                .center
                .into_iter()
                .chain(e.major)
                .chain(e.extrusion)
                .chain([e.ratio, e.start, e.end])
                .zip(&n)
            {
                near(a, *b);
            }
            let normal = [n[6], n[7], n[8]];
            let length = normal[0].hypot(normal[1]).hypot(normal[2]);
            let normal = normal.map(|v| v / length);
            let minor = [
                (normal[1] * n[5] - normal[2] * n[4]) * n[9],
                (normal[2] * n[3] - normal[0] * n[5]) * n[9],
                (normal[0] * n[4] - normal[1] * n[3]) * n[9],
            ];
            for fraction in [0., 0.25, 0.5, 1.] {
                let t = e.start + fraction * e.sweep().unwrap();
                point(
                    e.point(t).unwrap(),
                    std::array::from_fn(|i| n[i] + n[i + 3] * t.cos() + minor[i] * t.sin()),
                );
            }
            matched += 1;
        }
        println!("matched{matched} missing{missing}");
        if filename != "Dynblocks-2018.dwg" {
            assert_eq!(matched, 1);
            assert_eq!(missing, 0);
            assert_eq!(d.ellipses.len(), 1);
        } else {
            assert_eq!(matched, 162);
            assert_eq!(missing, 0);
            assert_eq!(d.ellipses.len(), 162);
        }
        assert!(read_ellipses(&bytes[..bytes.len() / 2], &Limits::default()).is_err());
    }
}
fn ellipse() -> Ellipse {
    Ellipse {
        info: EntityInfo {
            handle: 1,
            space: EntitySpace::Model,
            layer_handle: 2,
            color_index: 256,
            true_color: None,
            transparency: None,
            color_book_handle: None,
            shadow_flags: None,
            shadow_handle: None,
            invisible: false,
            linetype_scale: 1.,
            lineweight: 31,
            previous_entity: None,
            next_entity: None,
        },
        center: [10., 20., 30.],
        major: [2., 0., 0.],
        extrusion: [0., 0., -10.],
        ratio: 0.5,
        start: 0.,
        end: std::f64::consts::TAU,
    }
}
#[test]
fn wcs_negative_normal_shear_reflection_and_parameter_intervals() {
    let mut e = ellipse();
    point(e.point(0.).unwrap(), [12., 20., 30.]);
    point(
        e.point(std::f64::consts::FRAC_PI_2).unwrap(),
        [10., 19., 30.],
    );
    assert!(e.closed().unwrap());
    let transform = Affine3 {
        rows: [[-2., 1., 0., 100.], [0., 3., 0., 200.], [0., 0., 1., 7.]],
    };
    let [c, a, b] = e.placed_axes(transform).unwrap();
    point(c, [100., 260., 37.]);
    point(a, [-4., 0., 0.]);
    point(b, [-1., -3., 0.]);
    e.start = 5.;
    e.end = 1.;
    near(e.sweep().unwrap(), std::f64::consts::TAU - 4.);
    assert!(!e.closed().unwrap());
    e.end = e.start;
    near(e.sweep().unwrap(), 0.);
    e.end = e.start + 10.;
    assert!(e.sweep().is_err());
    e = ellipse();
    e.ratio = 0.;
    assert!(e.minor().is_err());
    e = ellipse();
    e.major = [0.; 3];
    assert!(e.minor().is_err());
    e = ellipse();
    e.major = [2., 0., 1.];
    assert!(e.minor().is_err());
    assert!(ellipse().point(f64::NAN).is_err());
}
