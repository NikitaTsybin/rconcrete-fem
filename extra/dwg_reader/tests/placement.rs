mod support;
use mini_fem_dwg_reader::{
    Affine3, EntityInfo, EntitySpace, ErrorKind, Insert, Limits, PrimitiveRef,
};
use std::collections::BTreeMap;

fn insert() -> Insert {
    Insert {
        info: EntityInfo {
            handle: 1,
            space: EntitySpace::Model,
            layer_handle: 1,
            color_index: 256,
            true_color: None,
            transparency: None,
            color_book_handle: None,
            shadow_flags: None,
            shadow_handle: None,
            invisible: false,
            linetype_scale: 1.0,
            lineweight: 31,
            previous_entity: None,
            next_entity: None,
        },
        block_handle: 2,
        position: [10.0, 20.0, 30.0],
        scale: [2.0, 3.0, 4.0],
        rotation: std::f64::consts::FRAC_PI_2,
        extrusion: [0.0, 0.0, 1.0],
        attributes: None,
        columns: 2,
        rows: 2,
        column_spacing: 5.0,
        row_spacing: 7.0,
    }
}

#[test]
fn insert_base_rotation_array_and_reflection_are_analytical() {
    let mut i = insert();
    let base = [1.0, 2.0, 3.0];
    let t = Affine3::from_insert(&i, base, 0, 0).unwrap();
    support::point(t.point([2.0, 4.0, 6.0]).unwrap(), [4.0, 22.0, 42.0]);
    support::point(
        Affine3::from_insert(&i, base, 1, 1)
            .unwrap()
            .point(base)
            .unwrap(),
        [3.0, 25.0, 30.0],
    );
    i.extrusion = [0.0, 0.0, -1.0];
    i.scale = [-2.0, 3.0, 1.0];
    i.rotation = 0.0;
    support::point(
        Affine3::from_insert(&i, [0.0; 3], 0, 0)
            .unwrap()
            .point([1.0, 2.0, 3.0])
            .unwrap(),
        [-8.0, 26.0, -33.0],
    );
    let a = Affine3::from_insert(&i, base, 0, 0).unwrap();
    let p = [2.0, 4.0, 6.0];
    support::point(
        a.compose(t).unwrap().point(p).unwrap(),
        a.point(t.point(p).unwrap()).unwrap(),
    );
}

#[test]
#[ignore = "requires public fixture, DWG_READER_FIXTURES"]
fn modelspace_insert_line_placements_match_independent_dxf_graph() {
    check_world_lines(support::drawing(), support::records());
}
fn check_world_lines(drawing: mini_fem_dwg_reader::Drawing, records: Vec<support::Record>) {
    let model = drawing.header.modelspace_handle;
    let block_ids: BTreeMap<_, _> = records
        .iter()
        .filter(|r| r.kind == "BLOCK_RECORD")
        .map(|r| (r.text(2).unwrap(), r.handle()))
        .collect();
    let bases: BTreeMap<_, _> = records
        .iter()
        .filter(|r| r.kind == "BLOCK")
        .map(|r| (r.text(2).unwrap(), r.point(10, [0.0; 3])))
        .collect();
    let layers: BTreeMap<_, _> = records
        .iter()
        .filter(|r| r.kind == "LAYER")
        .map(|r| (r.text(2).unwrap(), r))
        .collect();
    let mut groups: BTreeMap<u64, Vec<&support::Record>> = BTreeMap::new();
    for r in records
        .iter()
        .filter(|r| r.kind == "LINE" || r.kind == "INSERT")
    {
        let owner = r
            .fields
            .iter()
            .filter(|(c, _)| *c == 330)
            .last()
            .unwrap()
            .1
            .as_str();
        groups
            .entry(u64::from_str_radix(owner, 16).unwrap())
            .or_default()
            .push(r);
    }
    let mut expected = BTreeMap::new();
    #[allow(clippy::too_many_arguments)]
    fn visit<'a>(
        id: u64,
        groups: &BTreeMap<u64, Vec<&'a support::Record>>,
        ids: &BTreeMap<&str, u64>,
        bases: &BTreeMap<&str, [f64; 3]>,
        layers: &BTreeMap<&str, &support::Record>,
        path: &mut Vec<&'a support::Record>,
        parent_layer: Option<&str>,
        out: &mut BTreeMap<(Vec<u64>, u64), [[f64; 3]; 2]>,
    ) {
        if let Some(nodes) = groups.get(&id) {
            for r in nodes {
                let own_layer = r.text(8).unwrap_or("0");
                let layer = if own_layer == "0" {
                    parent_layer.unwrap_or("0")
                } else {
                    own_layer
                };
                let l = layers[layer];
                if r.number(60, 0.0) != 0.0
                    || l.number(70, 0.0) as u16 & 1 != 0
                    || l.number(62, 7.0) < 0.0
                {
                    continue;
                }
                if r.kind == "INSERT" {
                    assert_eq!(r.point(210, [0.0, 0.0, 1.0]), [0.0, 0.0, 1.0]);
                    path.push(r);
                    visit(
                        ids[r.text(2).unwrap()],
                        groups,
                        ids,
                        bases,
                        layers,
                        path,
                        Some(layer),
                        out,
                    );
                    path.pop();
                } else {
                    let transform = |mut p: [f64; 3]| {
                        for i in path.iter().rev() {
                            let base = bases[i.text(2).unwrap()];
                            let scale = [i.number(41, 1.0), i.number(42, 1.0), i.number(43, 1.0)];
                            let q: [f64; 3] = std::array::from_fn(|k| (p[k] - base[k]) * scale[k]);
                            let angle = i.number(50, 0.0).to_radians();
                            let at = i.point(10, [0.0; 3]);
                            p = [
                                at[0] + angle.cos() * q[0] - angle.sin() * q[1],
                                at[1] + angle.sin() * q[0] + angle.cos() * q[1],
                                at[2] + q[2],
                            ];
                        }
                        p
                    };
                    assert!(out
                        .insert(
                            (path.iter().map(|r| r.handle()).collect(), r.handle()),
                            [
                                transform(r.point(10, [0.0; 3])),
                                transform(r.point(11, [0.0; 3]))
                            ]
                        )
                        .is_none());
                }
            }
        }
    }
    visit(
        model,
        &groups,
        &block_ids,
        &bases,
        &layers,
        &mut Vec::new(),
        None,
        &mut expected,
    );
    let placed = drawing.modelspace_instances(&Limits::default()).unwrap();
    let lines: Vec<_> = placed
        .iter()
        .filter(|p| matches!(p.source, PrimitiveRef::Line(_)))
        .collect();
    assert_eq!(lines.len(), expected.len());
    assert!(lines.iter().any(|p| !p.insert_path.is_empty()));
    for p in lines {
        let want = expected
            .remove(&(p.insert_path.clone(), p.source_handle))
            .unwrap();
        let got = drawing.placed_line(p).unwrap();
        support::point(got[0], want[0]);
        support::point(got[1], want[1]);
    }
    assert!(expected.is_empty());
}

#[test]
#[ignore = "requires pinned R2018 example and independent DXF"]
fn modern_world_lines_match_dxf_and_counted_ownership_excludes_orphans() {
    let old_bytes = std::fs::read(support::path("example-2007.dwg")).unwrap();
    let old = mini_fem_dwg_reader::read_modern_primitives(&old_bytes, &Limits::default())
        .unwrap()
        .into_drawing()
        .unwrap();
    check_world_lines(old, support::records_file("example-2007.dxf"));
    let bytes = std::fs::read(support::path("example-2018.dwg")).unwrap();
    let raw = mini_fem_dwg_reader::read_modern_primitives(&bytes, &Limits::default()).unwrap();
    let drawing = raw.clone().into_drawing().unwrap();
    check_world_lines(drawing.clone(), support::records_file("example-2018.dxf"));
    let before = drawing.modelspace_instances(&Limits::default()).unwrap();
    let mut orphan = drawing.clone();
    let mut line = orphan.lines[0].clone();
    line.handle = u64::MAX;
    line.space = EntitySpace::Model;
    orphan.lines.push(line);
    assert_eq!(
        orphan.modelspace_instances(&Limits::default()).unwrap(),
        before
    );
    let mut bad = drawing.clone();
    let root = bad.blocks.get_mut(&bad.header.modelspace_handle).unwrap();
    let owned = root.owned_entities.as_mut().unwrap();
    owned.push(owned[0]);
    assert_eq!(
        bad.modelspace_instances(&Limits::default())
            .unwrap_err()
            .kind,
        ErrorKind::InvalidStructure
    );
    let mut bad = raw;
    bad.layers.values_mut().next().unwrap().color.value = 0xc0000000;
    assert_eq!(
        bad.into_drawing().unwrap_err().kind,
        ErrorKind::UnsupportedFeature
    );
}

#[test]
#[ignore = "requires public fixture, DWG_READER_FIXTURES"]
fn block_cycles_depth_budgets_missing_refs_and_hidden_layers_are_explicit() {
    let drawing = support::drawing();
    assert!(!drawing
        .modelspace_instances(&Limits::default())
        .unwrap()
        .is_empty());
    let limits = Limits {
        max_instances: 0,
        ..Limits::default()
    };
    assert_eq!(
        drawing.modelspace_instances(&limits).unwrap_err().kind,
        ErrorKind::LimitExceeded
    );
    let limits = Limits {
        max_block_depth: 0,
        ..Limits::default()
    };
    assert_eq!(
        drawing.modelspace_instances(&limits).unwrap_err().kind,
        ErrorKind::LimitExceeded
    );
    let mut bad = drawing.clone();
    bad.inserts[0].info.space = EntitySpace::Model;
    bad.inserts[0].block_handle = bad.header.modelspace_handle;
    assert_eq!(
        bad.modelspace_instances(&Limits::default())
            .unwrap_err()
            .kind,
        ErrorKind::InvalidStructure
    );
    let mut bad = drawing.clone();
    bad.inserts[0].info.space = EntitySpace::Model;
    bad.inserts[0].block_handle = u64::MAX;
    assert_eq!(
        bad.modelspace_instances(&Limits::default())
            .unwrap_err()
            .kind,
        ErrorKind::InvalidStructure
    );
    let mut hidden = drawing;
    for layer in hidden.layers.values_mut() {
        layer.flags |= 1;
    }
    assert!(hidden
        .modelspace_instances(&Limits::default())
        .unwrap()
        .is_empty());
}

#[test]
#[ignore = "requires public fixture, DWG_READER_FIXTURES"]
fn layer_zero_byblock_inheritance_and_xref_array_limits() {
    let mut drawing = support::drawing();
    let root = drawing.inserts[0].info.handle;
    let block = drawing.inserts[0].block_handle;
    let layer = drawing.inserts[0].info.layer_handle;
    drawing.inserts[0].info.color_index = 3;
    let zero = drawing
        .layers
        .values()
        .find(|l| l.name.as_ascii() == Some("0"))
        .unwrap()
        .handle;
    let mut source_handles = Vec::new();
    for l in &mut drawing.lines {
        if l.space == EntitySpace::OwnedBy(block) {
            l.layer_handle = zero;
            l.color_index = 0;
            source_handles.push(l.handle);
        }
    }
    let placed = drawing.modelspace_instances(&Limits::default()).unwrap();
    let inherited: Vec<_> = placed
        .iter()
        .filter(|p| {
            p.insert_path.first() == Some(&root) && source_handles.contains(&p.source_handle)
        })
        .collect();
    assert!(!inherited.is_empty());
    for p in inherited {
        assert_eq!(p.layer_handle, layer);
        assert_eq!(p.color_index, 3);
    }
    drawing.inserts[0].info.true_color = Some(0x00123456);
    let colored = drawing.modelspace_instances(&Limits::default()).unwrap();
    let inherited: Vec<_> = colored
        .iter()
        .filter(|p| {
            p.insert_path.first() == Some(&root) && source_handles.contains(&p.source_handle)
        })
        .collect();
    assert!(!inherited.is_empty());
    assert!(inherited.iter().all(|p| p.true_color == Some(0x00123456)));
    let mut bad = drawing.clone();
    bad.blocks.get_mut(&block).unwrap().is_xref = true;
    assert_eq!(
        bad.modelspace_instances(&Limits::default())
            .unwrap_err()
            .kind,
        ErrorKind::UnsupportedFeature
    );
    drawing.inserts[0].rows = 65535;
    drawing.inserts[0].columns = 65535;
    assert_eq!(
        drawing
            .modelspace_instances(&Limits::default())
            .unwrap_err()
            .kind,
        ErrorKind::LimitExceeded
    );
}
