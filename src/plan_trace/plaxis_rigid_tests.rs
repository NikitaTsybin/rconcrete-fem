use super::*;

fn source(id: u64, kind: Kind, points: Vec<Point>) -> Contour {
    let mut c: Contour = serde_json::from_value(serde_json::json!({
        "id":id,"kind":"Slab","points":points,"parent":null,
        "support_open":false,"load":null,"refinement":null,"curves":[]
    }))
    .unwrap();
    c.kind = kind;
    c.support_open = kind == Kind::Support;
    c
}
fn slab(id: u64) -> Contour {
    source(
        id,
        Kind::Slab,
        vec![
            [-2000., -2000.],
            [2000., -2000.],
            [2000., 2000.],
            [-2000., 2000.],
        ],
    )
}
fn fixture() -> (
    Vec<Contour>,
    BTreeMap<u64, Vec<f64>>,
    BTreeMap<u64, stiffness::Entry>,
) {
    let mut column = source(2, Kind::Column, vec![[100., 200.]]);
    column.column_angle = 0.37;
    // Deliberate original offsets: resolved elevations must not apply them twice.
    column.placement.bottom.offset_mm = 123.;
    let all = vec![slab(1), column, slab(3)];
    let lib = stiffness::Library::legacy_fixture();
    let mut bar = lib.entries[&3].clone();
    bar.width_mm = 400.;
    bar.material.thickness_mm = 600.;
    let materials = BTreeMap::from([
        (1, lib.entries[&1].clone()),
        (2, bar),
        (3, lib.entries[&1].clone()),
    ]);
    (
        all,
        BTreeMap::from([(1, vec![0.]), (2, vec![0., 3000.]), (3, vec![3000.])]),
        materials,
    )
}

#[test]
fn plaxis_rigid_column_has_rotated_perimeter_and_four_spokes_at_real_contacts() {
    let (mut all, mut heights, materials) = fixture();
    let mut remote = slab(4);
    for p in &mut remote.points {
        p[0] += 10000.;
    }
    all.push(remote);
    heights.insert(4, vec![1500.]);
    let mut materials = materials;
    materials.insert(4, materials[&1].clone());
    let before = serde_json::to_value(&all).unwrap();
    let rigid = RigidExport::build(&all, &heights, &materials, true, 500.).unwrap();
    assert_eq!(serde_json::to_value(&all).unwrap(), before);
    assert_eq!(rigid.segments.len(), 16);
    let section = crate::plan_trace::fem::beam::Section {
        material: materials[&2].material,
        width_mm: 400.,
    };
    let corners = crate::plan_trace::columns::section_corners(&all[1], &section);
    for z in [0., 3000.] {
        let at: Vec<_> = rigid.segments.iter().filter(|e| e[0][2] == z).collect();
        assert_eq!(at.len(), 8);
        for i in 0..4 {
            let p = corners[i];
            let q = corners[(i + 1) % 4];
            assert!(at.contains(&&[[100., 200., z], [p[0], p[1], z]]));
            assert!(at.contains(&&[[p[0], p[1], z], [q[0], q[1], z]]));
        }
    }
    let m = rigid.material.unwrap();
    assert_eq!(m.width_mm, 1000.);
    assert_eq!(m.material.thickness_mm, 1000.);
    assert_eq!(m.material.e_mpa, 30_000_000.);
    assert_eq!(m.material.weight.value, 0.);
}

#[test]
fn plaxis_rigid_toggle_holes_and_shared_levels_do_not_create_extra_cages() {
    let (mut all, mut heights, mut materials) = fixture();
    assert!(RigidExport::build(&all, &heights, &materials, false, 500.)
        .unwrap()
        .segments
        .is_empty());
    let mut hole = slab(4);
    hole.kind = Kind::Hole;
    hole.parent = Some(3);
    all.push(hole);
    // An opening fully removes contact at the upper end.
    assert_eq!(
        RigidExport::build(&all, &heights, &materials, true, 500.)
            .unwrap()
            .segments
            .len(),
        8
    );
    all.pop();
    all.push(slab(5));
    heights.insert(5, vec![3000.]);
    materials.insert(5, materials[&1].clone());
    // Two plates at one physical level still yield one cage.
    assert_eq!(
        RigidExport::build(&all, &heights, &materials, true, 500.)
            .unwrap()
            .segments
            .len(),
        16
    );
    let mut duplicate = all[1].clone();
    duplicate.id = 6;
    all.push(duplicate);
    heights.insert(6, heights[&2].clone());
    materials.insert(6, materials[&2].clone());
    let rigid = RigidExport::build(&all, &heights, &materials, true, 500.).unwrap();
    assert_eq!(rigid.segments.len(), 16);
}

#[test]
fn plaxis_rigid_common_material_scales_to_largest_physical_section() {
    let (all, heights, mut materials) = fixture();
    materials.get_mut(&2).unwrap().width_mm = 2500.;
    materials.get_mut(&2).unwrap().material.e_mpa = 100_000.;
    let rigid = RigidExport::build(&all, &heights, &materials, true, 500.).unwrap();
    let entry = rigid.material.unwrap();
    assert_eq!(entry.width_mm, 2500.);
    assert_eq!(entry.material.thickness_mm, 2500.);
    assert_eq!(entry.material.e_mpa, 100_000_000.);
}

#[test]
fn plaxis_wall_rigid_is_opt_in_and_transverse_without_longitudinal_locking() {
    let mut wall = source(2, Kind::Support, vec![[0., 0.], [2000., 0.]]);
    let mut all = vec![slab(1), wall.clone()];
    let lib = stiffness::Library::legacy_fixture();
    let materials = BTreeMap::from([(1, lib.entries[&1].clone()), (2, lib.entries[&2].clone())]);
    let heights = BTreeMap::from([(1, vec![1500.]), (2, vec![0., 3000.])]);
    assert!(RigidExport::build(&all, &heights, &materials, false, 500.)
        .unwrap()
        .segments
        .is_empty());
    wall.placement.wall_rigid_zones = true;
    all[1] = wall;
    let rigid = RigidExport::build(&all, &heights, &materials, false, 500.).unwrap();
    assert_eq!(rigid.segments.len(), 10);
    for [a, b] in rigid.segments {
        assert_eq!(a[0], b[0]);
        assert_eq!(a[1], 0.);
        assert_eq!(b[1].abs(), materials[&2].material.thickness_mm * 0.5);
        assert_eq!([a[2], b[2]], [1500.; 2]);
    }
}

#[test]
fn plaxis_rigid_python_keeps_last_plate_and_all_material_indices_and_weight() {
    let (all, heights, materials) = fixture();
    let rigid = RigidExport::build(&all, &heights, &materials, true, 500.).unwrap();
    let loads = LoadExport {
        factors: BTreeMap::new(),
        gravity: 10.,
        weight_factor: 1.,
        title: "Вес".into(),
        ..Default::default()
    };
    let txt = encode_with_rigid(&all, &heights, Some(&materials), Some(&loads), &rigid).unwrap();
    let py =
        python::encode_with_rigid(&all, &heights, Some(&materials), Some(&loads), &rigid).unwrap();
    assert_eq!(txt.lines, 17);
    assert_eq!(py.lines, 17);
    assert_eq!(py.text.matches("_slab(").count(), 3); // runtime definition + two plates
    assert_eq!(py.text.matches("_exec(\"_line ").count(), 17);
    assert_eq!(py.text.matches(".Beam.Material Materials[-1]").count(), 16);
    assert_eq!(py.text.matches(".Beam.Material Materials[-2]").count(), 1);
    assert!(py
        .text
        .lines()
        .filter(|l| l.starts_with("_slab("))
        .all(|l| l.ends_with("True, -3)")));
    assert_eq!(py.text.matches("_exec(\"_beammat ").count(), 2);
    let rigid_def = txt
        .text
        .lines()
        .find(|l| l.contains("\"RCF_RIGID\""))
        .unwrap();
    assert!(rigid_def.contains("\"Gamma\" 0.000000000"));
    assert!(rigid_def.contains("\"E\" 30000000000.000000000"));
    assert!(txt.text.contains("\"Gamma\" 27.500000000"));
    assert!(!py.text.contains("NO_CONTROLLERS"));
    if let Some(folder) = std::env::var_os("FEM_PLAXIS_RIGID_OUTPUT") {
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(PathBuf::from(&folder).join("rigid.py"), py.text).unwrap();
        std::fs::write(PathBuf::from(folder).join("rigid.txt"), txt.text).unwrap();
    }
}

#[test]
fn plaxis_rigid_app_uses_global_switch_and_preserves_project() {
    let (all, _, materials) = fixture();
    let mut app = App::new_project();
    app.contours = all;
    app.building.enabled = false;
    for (id, entry) in materials {
        app.stiffnesses.entries.insert(id + 100, entry);
        app.stiffnesses.assignments.insert(id, id + 100);
    }
    let off = app.encode_plaxis_view(ExportTarget::Python).unwrap();
    assert!(!off.text.contains("RCF_RIGID"));
    app.support_height.rigid_columns = true;
    let before = serde_json::to_value(app.project_snapshot()).unwrap();
    let on = app.encode_plaxis_view(ExportTarget::Python).unwrap();
    // Legacy view has plates at zero and the column spans the support extent.
    assert!(on.text.contains("RCF_RIGID"));
    assert_eq!(
        serde_json::to_value(app.project_snapshot()).unwrap(),
        before
    );
}
