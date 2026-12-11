mod support;
use mini_fem_dwg_reader::{
    hatches::{BoundaryGeometry, HatchVertex},
    read_drawing, CadText, EntitySpace, ErrorKind, Limits, PrimitiveRef,
};
fn near(a: [f64; 3], b: [f64; 3]) {
    for i in 0..3 {
        support::close(a[i], b[i]);
    }
}
#[test]
#[ignore = "requires pinned DWG_READER_FIXTURES"]
fn unified_drawing_contains_all_new_kinds_and_shared_wire_parameters() {
    for filename in [
        "example_2000.dwg",
        "example-2007.dwg",
        "example-2010.dwg",
        "example-2013.dwg",
        "example-2018.dwg",
    ] {
        let bytes = std::fs::read(support::path(filename)).unwrap();
        let d = read_drawing(&bytes, &Limits::default()).unwrap();
        assert_eq!(d.texts.len(), 2);
        assert_eq!(d.mtexts.len(), 18);
        assert_eq!(d.ellipses.len(), 1);
        assert_eq!(d.hatches.len(), 1);
        assert!(d.skipped_features.is_empty());
        for kind in [1, 0x2c, 0x23, 0x4e] {
            assert!(!d.skipped_object_types.contains_key(&kind));
        }
        let t = d.mtexts.iter().find(|t| t.info.handle == 0x388).unwrap();
        near(t.insertion, [830.4162903178994, 10749.31137095713, 0.]);
        assert_eq!(t.text.to_utf8().unwrap(), "1504,68");
        let p = d.ellipses[0].point(0.).unwrap();
        near(p, [2311.3011778056607, 3260.062676885748, 0.]);
        assert_eq!(d.hatches[0].name.to_utf8().unwrap(), "ANGLE");
        assert!(read_drawing(&bytes[..bytes.len() / 2], &Limits::default()).is_err());
    }
}
#[test]
#[ignore = "requires pinned DWG_READER_FIXTURES"]
fn text_and_hatch_budgets_are_fatal_not_partial_success() {
    let bytes = std::fs::read(support::path("example_2000.dwg")).unwrap();
    for limits in [
        Limits {
            max_text_bytes: 1,
            ..Default::default()
        },
        Limits {
            max_hatch_items: 1,
            ..Default::default()
        },
    ] {
        assert_eq!(
            read_drawing(&bytes, &limits).unwrap_err().kind,
            ErrorKind::LimitExceeded
        );
    }
}
#[test]
#[ignore = "requires pinned DWG_READER_FIXTURES"]
fn new_types_share_counted_ownership_insert_color_layer_and_visibility_policy() {
    for filename in ["example_2000.dwg", "example-2018.dwg"] {
        let mut d = read_drawing(
            &std::fs::read(support::path(filename)).unwrap(),
            &Limits::default(),
        )
        .unwrap();
        for layer in d.layers.values_mut() {
            layer.flags &= !3;
            layer.color_index = layer.color_index.saturating_abs();
        }
        let zero = d
            .layers
            .values()
            .find(|l| l.name.bytes == b"0")
            .unwrap()
            .handle;
        let root = d.header.modelspace_handle;
        let i = d
            .inserts
            .iter()
            .position(|i| {
                matches!(i.info.space, EntitySpace::Model)
                    || i.info.space == EntitySpace::OwnedBy(root)
            })
            .unwrap();
        let block = d.inserts[i].block_handle;
        let parent_layer = d.inserts[i].info.layer_handle;
        let insert_handle = d.inserts[i].info.handle;
        d.blocks.get_mut(&block).unwrap().base = [0.; 3];
        let insert = &mut d.inserts[i];
        insert.position = [10., 20., 30.];
        insert.scale = [2., 3., 1.];
        insert.rotation = std::f64::consts::FRAC_PI_2;
        insert.extrusion = [0., 0., 1.];
        insert.rows = 1;
        insert.columns = 1;
        insert.info.true_color = Some(0x123456);
        insert.info.color_index = 3;
        insert.info.invisible = false;
        let mut info = d.mtexts[0].info.clone();
        info.space = EntitySpace::OwnedBy(block);
        info.layer_handle = zero;
        info.color_index = 0;
        info.true_color = None;
        info.color_book_handle = None;
        info.invisible = false;
        info.transparency = Some(0x0200007f);
        let handles = [1_000_001, 1_000_002, 1_000_003, 1_000_004];
        let mut text = d.texts[0].clone();
        text.info = info.clone();
        text.info.handle = handles[0];
        text.insertion = [1., 2.];
        text.alignment = [1., 2.];
        text.elevation = 3.;
        text.extrusion = [0., 0., 1.];
        d.texts.push(text);
        let mut mtext = d.mtexts[0].clone();
        mtext.info = info.clone();
        mtext.info.handle = handles[1];
        mtext.insertion = [1., 2., 3.];
        d.mtexts.push(mtext);
        let mut ellipse = d.ellipses[0].clone();
        ellipse.info = info.clone();
        ellipse.info.handle = handles[2];
        ellipse.center = [1., 2., 3.];
        d.ellipses.push(ellipse);
        let mut hatch = d.hatches[0].clone();
        hatch.info = info;
        hatch.info.handle = handles[3];
        hatch.elevation = 3.;
        hatch.extrusion = [0., 0., 1.];
        hatch.paths.truncate(1);
        hatch.paths[0].geometry = BoundaryGeometry::Polyline {
            closed: true,
            bulges_present: false,
            vertices: [[1., 2.], [2., 2.], [2., 3.], [1., 3.]]
                .into_iter()
                .map(|point| HatchVertex { point, bulge: 0. })
                .collect(),
        };
        d.hatches.push(hatch);
        if let Some(owned) = &mut d.blocks.get_mut(&block).unwrap().owned_entities {
            owned.extend(handles);
        }
        let ghost_handle = 1_000_100;
        let ghost_block = 1_000_200;
        let mut unused = d.blocks[&block].clone();
        unused.handle = ghost_block;
        unused.name = CadText::from_unicode("Unused".into());
        unused.owned_entities = unused.owned_entities.as_ref().map(|_| vec![ghost_handle]);
        d.blocks.insert(ghost_block, unused);
        let mut ghost = d.texts.last().unwrap().clone();
        ghost.info.handle = ghost_handle;
        ghost.info.space = EntitySpace::OwnedBy(ghost_block);
        d.texts.push(ghost);
        let placed = d.modelspace_instances(&Limits::default()).unwrap();
        assert!(!placed.iter().any(|p| p.source_handle == ghost_handle));
        let children: Vec<_> = placed
            .iter()
            .filter(|p| {
                p.insert_path.first() == Some(&insert_handle) && handles.contains(&p.source_handle)
            })
            .collect();
        assert_eq!(children.len(), 4);
        for p in &children {
            assert_eq!(p.layer_handle, parent_layer);
            assert_eq!(p.true_color, Some(0x123456));
            assert_eq!(p.transparency, Some(0x0200007f));
            let source = match p.source {
                PrimitiveRef::Text(index) => d.texts[index].world_insertion().unwrap(),
                PrimitiveRef::MText(index) => d.mtexts[index].insertion,
                PrimitiveRef::Ellipse(index) => d.ellipses[index].center,
                PrimitiveRef::Hatch(index) => {
                    let rings = d.hatches[index]
                        .boundary_rings(p.transform, 1., &Default::default())
                        .unwrap();
                    support::close(rings[0][0][0], 4.);
                    support::close(rings[0][0][1], 22.);
                    [1., 2., 3.]
                }
                _ => panic!("new primitive expected"),
            };
            near(p.transform.point(source).unwrap(), [4., 22., 33.]);
            near(p.transform.vector([1., 0., 0.]).unwrap(), [0., 2., 0.]);
        }
        d.layers.get_mut(&parent_layer).unwrap().flags |= 2;
        assert!(!d
            .modelspace_instances(&Limits::default())
            .unwrap()
            .iter()
            .any(|p| p.insert_path.first() == Some(&insert_handle)
                && handles.contains(&p.source_handle)));
    }
}
