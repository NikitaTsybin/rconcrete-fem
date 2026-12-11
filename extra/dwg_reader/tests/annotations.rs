use mini_fem_dwg_reader::{annotations::read_annotations, Limits};
fn near(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-9 * b.abs().max(1.), "{a} != {b}");
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|v| format!("{v:02x}")).collect()
}
fn text_equal(actual: &str, expected_hex: &str) {
    if hex(actual.as_bytes()) == expected_hex {
        return;
    }
    let bytes: Vec<u8> = expected_hex
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect();
    let expected = std::str::from_utf8(&bytes).unwrap();
    // CAD writers can encode the same Unicode scalar directly in DWG TU and
    // as a literal CAD Unicode escape in DXF. Preserve raw data, compare meaning.
    let actual = mini_fem_dwg_reader::plain_text::normalize(actual, &Default::default()).unwrap();
    let expected =
        mini_fem_dwg_reader::plain_text::normalize(expected, &Default::default()).unwrap();
    assert_eq!(actual, expected);
}
#[test]
#[ignore = "requires pinned DWG_READER_FIXTURES"]
fn annotations_match_independent_paired_dxf() {
    let root = std::path::PathBuf::from(std::env::var_os("DWG_READER_FIXTURES").unwrap());
    for (version, file) in [
        ("2000", "example_2000.dwg"),
        ("2007", "example-2007.dwg"),
        ("2010", "example-2010.dwg"),
        ("2013", "example-2013.dwg"),
        ("2018", "example-2018.dwg"),
    ] {
        let path = if matches!(version, "2010" | "2013") {
            root.clone().join(file)
        } else {
            root.join(file)
        };
        let bytes = std::fs::read(path).unwrap();
        let drawing = read_annotations(&bytes, &Limits::default()).unwrap();
        assert_eq!(drawing.texts.len(), 2);
        assert_eq!(drawing.mtexts.len(), 18);
        for line in include_str!("data/annotation_golden.tsv")
            .lines()
            .filter(|s| !s.starts_with('#'))
        {
            let f: Vec<_> = line.split('\t').collect();
            if f[0] != version {
                continue;
            }
            let handle = u64::from_str_radix(f[2], 16).unwrap();
            let layer = u64::from_str_radix(f[3], 16).unwrap();
            let style = u64::from_str_radix(f[4], 16).unwrap();
            let n: Vec<f64> = f[6..].iter().map(|v| v.parse().unwrap()).collect();
            println!("{version} {} handle{handle:X}", f[1]);
            if f[1] == "TEXT" {
                let t = drawing
                    .texts
                    .iter()
                    .find(|t| t.info.handle == handle)
                    .unwrap();
                assert_eq!(t.info.layer_handle, layer);
                assert_eq!(t.style_handle, style);
                text_equal(&t.text.to_utf8().unwrap(), f[5]);
                for (a, b) in t.insertion.into_iter().zip(&n[..2]) {
                    near(a, *b);
                }
                near(t.elevation, n[2]);
                for (a, b) in t.alignment.into_iter().zip(&n[3..5]) {
                    near(a, *b);
                }
                for (a, b) in t.extrusion.into_iter().zip(&n[6..9]) {
                    near(a, *b);
                }
                near(t.height, n[9]);
                near(t.width_factor, n[10]);
                near(t.rotation, n[11]);
                near(t.oblique, n[12]);
                assert_eq!(t.generation, n[13] as u16);
                assert_eq!(t.horizontal, n[14] as u16);
                assert_eq!(t.vertical, n[15] as u16);
            } else {
                let t = drawing
                    .mtexts
                    .iter()
                    .find(|t| t.info.handle == handle)
                    .unwrap();
                assert_eq!(t.info.layer_handle, layer);
                assert_eq!(t.style_handle, style);
                text_equal(&t.text.to_utf8().unwrap(), f[5]);
                for (a, b) in t.insertion.into_iter().zip(&n[..3]) {
                    near(a, *b);
                }
                for (a, b) in t.x_axis.into_iter().zip(&n[3..6]) {
                    near(a, *b);
                }
                for (a, b) in t.extrusion.into_iter().zip(&n[6..9]) {
                    near(a, *b);
                }
                near(t.height, n[9]);
                near(t.rectangle_width, n[10]);
                assert_eq!(t.attachment, n[13] as u16);
                assert_eq!(t.direction, n[14] as u16);
                assert_eq!(t.line_spacing_style, n[15] as u16);
                near(t.line_spacing_factor, n[19]);
                if n[17].is_finite() {
                    near(t.extents_width, n[17]);
                }
                if n[18].is_finite() {
                    near(t.extents_height, n[18]);
                }
            }
        }
        assert!(read_annotations(&bytes[..bytes.len() / 2], &Limits::default()).is_err());
    }
}
