use mini_fem_dwg_reader::{
    hatches::{read_hatches, BoundaryGeometry, Edge},
    Limits,
};
fn near(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-9 * b.abs().max(1.), "{a} != {b}");
}
#[test]
#[ignore = "requires pinned public and isolated next_entities fixtures"]
fn raw_hatch_boundaries_pattern_and_handles_match_independent_dxf() {
    let root = std::path::PathBuf::from(std::env::var_os("DWG_READER_FIXTURES").unwrap());
    let next = root.clone();
    for file in [
        "example_2000.dwg",
        "example-2007.dwg",
        "example-2010.dwg",
        "example-2013.dwg",
        "example-2018.dwg",
        "Dynblocks-2018.dwg",
    ] {
        let extra = matches!(file, "example-2010.dwg" | "example-2013.dwg");
        let source = if extra { "example-2007.dwg" } else { file };
        let bytes = std::fs::read(if extra {
            next.join(file)
        } else {
            root.join(file)
        })
        .unwrap();
        let d = read_hatches(&bytes, &Limits::default()).unwrap();
        assert_eq!(
            d.hatches.len(),
            if file.starts_with("Dynblocks") { 4 } else { 1 }
        );
        for line in include_str!("data/hatch_golden.tsv")
            .lines()
            .filter(|s| !s.starts_with('#'))
        {
            let f: Vec<_> = line.split('\t').collect();
            if f[1] != source {
                continue;
            }
            let handle = u64::from_str_radix(f[2], 16).unwrap();
            let h = d.hatches.iter().find(|h| h.info.handle == handle).unwrap();
            let n = |i: usize| f[i].parse::<f64>().unwrap();
            let ix = |i: usize| f[i].parse::<usize>().unwrap();
            match f[0] {
                "H" => {
                    assert_eq!(h.info.layer_handle, u64::from_str_radix(f[3], 16).unwrap());
                    assert_eq!(h.name.to_utf8().unwrap(), f[4]);
                    assert_eq!(h.solid, ix(5) != 0);
                    assert_eq!(h.associative, ix(6) != 0);
                    assert_eq!(usize::from(h.style), ix(7));
                    assert_eq!(usize::from(h.pattern_type), ix(8));
                    near(h.elevation, n(9));
                    for i in 0..3 {
                        near(h.extrusion[i], n(10 + i));
                    }
                    assert_eq!(h.paths.len(), ix(13));
                }
                "B" => {
                    let p = &h.paths[ix(3)];
                    assert_eq!(p.flags, ix(4) as u32);
                    match &p.geometry {
                        BoundaryGeometry::Polyline {
                            closed,
                            bulges_present,
                            vertices,
                        } => {
                            assert_eq!(ix(5), 1);
                            assert_eq!(*closed, ix(6) != 0);
                            assert_eq!(*bulges_present, ix(7) != 0);
                            assert_eq!(vertices.len(), ix(8));
                        }
                        BoundaryGeometry::Edges(edges) => {
                            assert_eq!(ix(5), 0);
                            assert_eq!(edges.len(), ix(8));
                        }
                    }
                }
                "V" => {
                    let BoundaryGeometry::Polyline { vertices, .. } = &h.paths[ix(3)].geometry
                    else {
                        panic!("polyline expected")
                    };
                    let v = &vertices[ix(4)];
                    near(v.point[0], n(5));
                    near(v.point[1], n(6));
                    near(v.bulge, n(7));
                }
                "L" => {
                    let BoundaryGeometry::Edges(edges) = &h.paths[ix(3)].geometry else {
                        panic!("edges expected")
                    };
                    let Edge::Line { start, end } = &edges[ix(4)] else {
                        panic!("line expected")
                    };
                    near(start[0], n(5));
                    near(start[1], n(6));
                    near(end[0], n(7));
                    near(end[1], n(8));
                }
                "A" => {
                    let BoundaryGeometry::Edges(edges) = &h.paths[ix(3)].geometry else {
                        panic!("edges expected")
                    };
                    let Edge::Arc {
                        center,
                        radius,
                        start,
                        end,
                        ccw,
                    } = &edges[ix(4)]
                    else {
                        panic!("arc expected")
                    };
                    near(center[0], n(5));
                    near(center[1], n(6));
                    near(*radius, n(7));
                    near(*start, n(8));
                    near(*end, n(9));
                    assert_eq!(*ccw, ix(10) != 0);
                }
                "R" => assert_eq!(
                    h.paths[ix(3)].object_handles[ix(4)],
                    u64::from_str_radix(f[5], 16).unwrap()
                ),
                "P" => {
                    let p = h.pattern.as_ref().unwrap();
                    near(p.angle, n(3));
                    near(p.scale, n(4));
                    assert_eq!(p.double_hatch, ix(5) != 0);
                    assert_eq!(p.lines.len(), ix(6));
                }
                "D" => {
                    let p = &h.pattern.as_ref().unwrap().lines[ix(3)];
                    near(p.angle, n(4));
                    near(p.origin[0], n(5));
                    near(p.origin[1], n(6));
                    near(p.offset[0], n(7));
                    near(p.offset[1], n(8));
                    assert_eq!(p.dashes.len(), ix(9));
                }
                "X" => near(h.pattern.as_ref().unwrap().lines[ix(3)].dashes[ix(4)], n(5)),
                "I" => near(h.pixel_size.unwrap(), n(3)),
                "N" => assert_eq!(h.seeds.len(), ix(3)),
                "S" => {
                    near(h.seeds[ix(3)][0], n(4));
                    near(h.seeds[ix(3)][1], n(5));
                }
                _ => panic!("unknown oracle row"),
            }
        }
        assert!(read_hatches(&bytes[..bytes.len() / 2], &Limits::default()).is_err());
        let limited = Limits {
            max_hatch_items: 2,
            ..Limits::default()
        };
        assert!(read_hatches(&bytes, &limited).is_err());
    }
}
