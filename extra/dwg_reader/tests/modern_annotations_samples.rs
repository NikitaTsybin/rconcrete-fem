use mini_fem_dwg_reader::{annotations::read_annotations, ellipses::read_ellipses, Limits};
fn near(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-9 * b.abs().max(1.), "{a} != {b}");
}
#[test]
#[ignore = "requires isolated pinned next_entities/fixtures"]
fn r2010_r2013_mtext_and_ellipse_match_independent_source_dxf() {
    let root =
        std::path::PathBuf::from(std::env::var_os("DWG_READER_FIXTURES").expect("public fixtures"));
    for version in ["2010", "2013"] {
        let a = read_annotations(
            &std::fs::read(root.join(format!("Text-{version}.dwg"))).unwrap(),
            &Limits::default(),
        )
        .unwrap();
        let e = read_ellipses(
            &std::fs::read(root.join(format!("Ellipse-{version}.dwg"))).unwrap(),
            &Limits::default(),
        )
        .unwrap();
        let mut mt = 0;
        let mut ell = 0;
        for line in include_str!("data/modern_samples.tsv").lines() {
            let f: Vec<_> = line.split('\t').collect();
            let handle = u64::from_str_radix(f[1], 16).unwrap();
            let layer = u64::from_str_radix(f[2], 16).unwrap();
            if f[0] == "MTEXT" {
                let t = a.mtexts.iter().find(|t| t.info.handle == handle).unwrap();
                assert_eq!(t.info.layer_handle, layer);
                assert_eq!(t.style_handle, u64::from_str_radix(f[3], 16).unwrap());
                let hex: String = t
                    .text
                    .to_utf8()
                    .unwrap()
                    .as_bytes()
                    .iter()
                    .map(|v| format!("{v:02x}"))
                    .collect();
                assert_eq!(hex, f[4]);
                let n: Vec<f64> = f[5..].iter().map(|v| v.parse().unwrap()).collect();
                for (x, y) in t
                    .insertion
                    .into_iter()
                    .chain(t.x_axis)
                    .chain(t.extrusion)
                    .chain([
                        t.height,
                        t.rectangle_width,
                        f64::from(t.attachment),
                        f64::from(t.direction),
                        f64::from(t.line_spacing_style),
                        t.line_spacing_factor,
                    ])
                    .zip(n)
                {
                    near(x, y);
                }
                mt += 1;
            } else {
                let t = e.ellipses.iter().find(|t| t.info.handle == handle).unwrap();
                assert_eq!(t.info.layer_handle, layer);
                let n: Vec<f64> = f[3..].iter().map(|v| v.parse().unwrap()).collect();
                for (x, y) in t
                    .center
                    .into_iter()
                    .chain(t.major)
                    .chain(t.extrusion)
                    .chain([t.ratio, t.start, t.end])
                    .zip(n)
                {
                    near(x, y);
                }
                ell += 1;
            }
        }
        assert_eq!(mt, a.mtexts.len());
        assert_eq!(ell, e.ellipses.len());
        assert_eq!(mt, 1);
        assert_eq!(ell, 1);
    }
}
