use super::*;

#[test]
fn touching_holes_keep_area_and_empty_interiors() {
    // Two pairs of holes share individual vertices, but never an area.
    let outer = polygon(&[[0., 0.], [14000., 0.], [14000., 6000.], [0., 6000.]]);
    let holes = [
        polygon(&[
            [1000., 1000.],
            [1000., 4000.],
            [4000., 4000.],
            [4000., 2500.],
            [2500., 2500.],
            [2500., 1000.],
        ]),
        polygon(&[
            [4000., 1500.],
            [4000., 2500.],
            [4300., 2400.],
            [4500., 2200.],
            [4500., 1800.],
            [4800., 1800.],
            [4800., 1400.],
            [5300., 1300.],
            [5200., 900.],
            [4500., 1000.],
            [4500., 1500.],
        ]),
        polygon(&[
            [10000., 3000.],
            [10000., 3300.],
            [10300., 3320.],
            [10300., 3020.],
        ]),
        polygon(&[
            [10300., 2720.],
            [10300., 3020.],
            [10600., 3040.],
            [10620., 2720.],
        ]),
    ];
    let region = Polygon::new(
        outer.exterior().clone(),
        holes.iter().map(|h| h.exterior().clone()).collect(),
    );
    let expected = region.unsigned_area();
    let parts = surface_parts(
        MultiPolygon(vec![region.clone()]),
        1,
        SurfaceEncoding::Commands,
    )
    .unwrap();
    let actual = parts.iter().map(Area::unsigned_area).sum::<f64>();
    assert!((actual - expected).abs() < expected * 1e-8);
    for p in parts {
        assert!(p.difference(&region).unsigned_area() < expected * 1e-8);
        for h in &holes {
            assert!(p.intersection(h).unsigned_area() < expected * 1e-8);
        }
    }
}

fn contour(id: u64, kind: Kind) -> Contour {
    let mut c = Contour {
        id,
        kind,
        ..serde_json::from_value(serde_json::json!({
            "id":id,"kind":"Slab","parent":null,
            "points":[[0.,0.],[4000.,0.],[4000.,4000.],[0.,4000.]],
            "support_open":false,"load":null,"refinement":null,"curves":[]
        }))
        .unwrap()
    };
    if kind == Kind::Beam {
        c.points.truncate(2);
        c.support_open = true;
    }
    c
}

#[test]
fn overlapping_line_loads_attach_once_and_preserve_unattached_portions() {
    let mut beam = contour(1, Kind::Beam);
    beam.points = vec![[2000., 5000.], [8000., 5000.]];
    beam.column_angle = 0.3;
    let line = |id, case_id, value, x: [f64; 2], y| Contour {
        points: x.map(|x| [x, y]).into(),
        load: Some(loads::LoadData {
            direction: loads::Direction::Z,
            moment: false,
            additive: false,
            name: format!("q{id}"),
            mesh_constraint: false,
            case_id,
            magnitude: loads::Magnitude {
                value,
                units: loads::ForceUnits::KiloNewton,
            },
            closed: false,
        }),
        support_open: true,
        ..contour(id, Kind::LoadLine)
    };
    let all = vec![
        beam,
        line(2, 1, 10., [1000., 9000.], 5000.),
        line(3, 2, 10., [6000., 4000.], 5000.),
        line(4, 1, 3., [1000., 5000.], 8000.),
        line(5, 1, 7., [3000., 7000.], 8000.),
        line(6, 1, -4., [2000., 8000.], 6000.),
        line(7, 1, 4., [8000., 2000.], 6000.),
        line(8, 1, 5., [8000., 2000.], 5000.),
    ];
    // Load 8 matches in XY only.
    let heights = all
        .iter()
        .map(|c| (c.id, vec![if c.id == 8 { -2000. } else { 0. }]))
        .collect();
    let materials = BTreeMap::from([(1, stiffness::Library::default().entries[&3].clone())]);
    let loads = LoadExport {
        factors: BTreeMap::from([(1, 1.), (2, 2.)]),
        gravity: 10.,
        weight_factor: 0.,
        title: "Partial line load overlap".into(),
        ..Default::default()
    };
    let export = encode_with_surfaces(
        &all,
        &heights,
        Some(&materials),
        Some(&loads),
        &RigidExport::default(),
        SurfaceEncoding::Project,
    )
    .unwrap();
    assert_eq!((export.lines, export.loads), (3, 9));
    let attached: Vec<f64> = export
        .text
        .lines()
        .filter_map(|line| {
            line.strip_prefix("_lineload Lines[-1] \"qz_start\" ")
                .map(|data| data.split_whitespace().next().unwrap().parse().unwrap())
        })
        .collect();
    assert_eq!(attached, [-10., -30., -10.]);
    assert!(export
        .text
        .contains("_line 4.000000000 5.000000000 0.000000000 6.000000000 5.000000000 0.000000000"));
    assert!(export.text.contains("_lineload (3.000000000 8.000000000 0.000000000) (5.000000000 8.000000000 0.000000000) \"qz_start\" -10."));
    assert!(!export.text.contains("_lineload (2.000000000 6.000000000"));
    let native = plaxis_offline_writer::project::encode(&export.text, "LineOverlap").unwrap();
    assert_eq!((native.beams, native.line_loads), (3, 9));
    let python = python::encode(&all, &heights, Some(&materials), Some(&loads)).unwrap();
    assert!(python
        .text
        .contains(r#"_exec("_lineload Lines[-1] \"qz_start\" -30.000000000"#));
    if let Some(dir) = std::env::var_os("FEM_PLAXIS_LINE_QA") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(dir.join("LineOverlap.p3dat")).unwrap();
        std::fs::write(dir.join("LineOverlap.p3dat/data.plxml"), native.xml).unwrap();
        std::fs::write(
            dir.join("LineOverlap.p3d"),
            plaxis_offline_writer::project::project_history(),
        )
        .unwrap();
        std::fs::write(dir.join("model.py"), python.text).unwrap();
        std::fs::write(dir.join("model.txt"), export.text).unwrap();
    }

    let full = [
        all[0].clone(),
        line(2, 1, 10., [2000., 8000.], 5000.),
        line(3, 1, 20., [8000., 2000.], 5000.),
    ];
    let full = encode(&full, &heights, Some(&materials), Some(&loads)).unwrap();
    assert_eq!((full.lines, full.loads), (1, 1));
    assert!(full.text.contains("_lineload Lines[-1] \"qz_start\" -30."));
}

#[test]
fn materials_are_shared_and_assignments_survive_interleaved_sections() {
    let all = vec![
        contour(1, Kind::Slab),
        contour(2, Kind::Beam),
        contour(3, Kind::Slab),
    ];
    let library = stiffness::Library::legacy_fixture();
    let plate = library.entries[&1].clone();
    let beam = library.entries[&3].clone();
    let mut renamed = plate.clone();
    renamed.name = "Другой ID и имя той же пластины".into();
    renamed.width_mm = 999.; // irrelevant to a plate
    let entries = BTreeMap::from([(1, plate), (2, beam), (3, renamed)]);
    let heights = BTreeMap::from([(1, vec![3000.]), (2, vec![3000.]), (3, vec![6000.])]);
    let catalog = MaterialCatalog::build(&all, Some(&entries), None).unwrap();
    assert_eq!(catalog.indices, BTreeMap::from([(1, -2), (2, -1), (3, -2)]));
    let txt = encode(&all, &heights, Some(&entries), None).unwrap();
    assert_eq!(txt.text.matches("_platemat ").count(), 1);
    assert_eq!(txt.text.matches("_beammat ").count(), 1);
    assert_eq!(txt.text.matches(".Plate.Material Materials[-2]").count(), 2);
    let py = python::encode(&all, &heights, Some(&entries), None).unwrap();
    assert_eq!(py.text.matches("_exec(\"_platemat ").count(), 1);
    assert_eq!(py.text.matches("_exec(\"_beammat ").count(), 1);
    let slabs: Vec<_> = py
        .text
        .lines()
        .filter(|s| s.starts_with("_slab("))
        .collect();
    assert_eq!(slabs.len(), 2);
    assert!(slabs.iter().all(|s| s.ends_with("True, -2)")));
}

#[test]
fn section_keys_keep_dimensions_elastic_properties_and_density_distinct() {
    let base = stiffness::Library::legacy_fixture().entries[&1].clone();
    let all = (1..=7)
        .map(|id| contour(id, Kind::Slab))
        .collect::<Vec<_>>();
    let mut entries = all
        .iter()
        .map(|c| (c.id, base.clone()))
        .collect::<BTreeMap<_, _>>();
    entries.get_mut(&2).unwrap().family = stiffness::Family::Wall;
    entries.get_mut(&3).unwrap().material.thickness_mm += 20.;
    entries.get_mut(&4).unwrap().material.e_mpa += 1000.;
    entries.get_mut(&5).unwrap().material.nu += 0.05;
    entries.get_mut(&6).unwrap().material.weight.value += 0.1;
    entries.get_mut(&7).unwrap().name = "Дубликат другого имени".into();
    let catalog = MaterialCatalog::build(&all, Some(&entries), None).unwrap();
    assert_eq!(catalog.definitions.matches("_platemat ").count(), 5);
    assert_eq!(catalog.indices[&1], catalog.indices[&2]);
    assert_eq!(catalog.indices[&1], catalog.indices[&7]);
    let bars = vec![
        contour(1, Kind::Beam),
        contour(2, Kind::Beam),
        contour(3, Kind::Beam),
    ];
    let mut entries = bars
        .iter()
        .map(|c| (c.id, base.clone()))
        .collect::<BTreeMap<_, _>>();
    for entry in entries.values_mut() {
        entry.family = stiffness::Family::Beam;
    }
    entries.get_mut(&2).unwrap().family = stiffness::Family::Column;
    entries.get_mut(&3).unwrap().width_mm += 50.;
    let catalog = MaterialCatalog::build(&bars, Some(&entries), None).unwrap();
    assert_eq!(catalog.definitions.matches("_beammat ").count(), 2);
    assert_eq!(catalog.indices[&1], catalog.indices[&2]);
    entries.get_mut(&3).unwrap().width_mm = f64::NAN;
    assert!(MaterialCatalog::build(&bars, Some(&entries), None).is_err());
}

#[test]
fn rotated_members_keep_section_height_direction_and_share_material() {
    let mut all = Vec::new();
    let mut heights = BTreeMap::new();
    let mut expected = Vec::new();
    let cases = [
        (Kind::Column, vec![[0., 0.]], None, 0.),
        (
            Kind::Column,
            vec![[2000., 0.]],
            None,
            std::f64::consts::FRAC_PI_2,
        ),
        (Kind::Beam, vec![[0., 2000.], [6000., 2000.]], None, 0.),
        (Kind::Beam, vec![[0., 4000.], [6000., 4000.]], None, 0.37),
        (
            Kind::Beam,
            vec![[0., 6000.], [4000., 9000.]],
            Some(vec![0., 3000.]),
            -0.23,
        ),
        (
            Kind::Beam,
            vec![[0., 10000.], [3000., 10000.], [3000., 13000.]],
            None,
            0.25,
        ),
    ];
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    for (i, (kind, points, free, roll)) in cases.into_iter().enumerate() {
        let id = i as u64 + 1;
        let mut c = contour(id, kind);
        c.points = points;
        c.column_angle = roll;
        c.placement.beam_z_mm = free;
        let z = if kind == Kind::Column || c.is_free_beam() {
            vec![0., 3000.]
        } else {
            vec![3000.]
        };
        let path = if kind == Kind::Column {
            vec![
                [c.points[0][0], c.points[0][1], 0.],
                [c.points[0][0], c.points[0][1], 3000.],
            ]
        } else {
            c.beam_path([z[0], *z.last().unwrap()])
        };
        for pair in path.windows(2) {
            let d: [f64; 3] = std::array::from_fn(|j| pair[1][j] - pair[0][j]);
            let l = d.iter().map(|v| v * v).sum::<f64>().sqrt();
            let x = d.map(|v| v / l);
            // Independent construction: project the reference height into the
            // section plane, then rotate it with Rodrigues' formula.
            let reference = if x[2].abs() < 0.95 {
                [0., 0., 1.]
            } else {
                [0., 1., 0.]
            };
            let dot = (0..3).map(|j| reference[j] * x[j]).sum::<f64>();
            let v: [f64; 3] = std::array::from_fn(|j| reference[j] - dot * x[j]);
            let norm = v.iter().map(|v| v * v).sum::<f64>().sqrt();
            let v = v.map(|v| v / norm);
            let tangent = cross(x, v);
            let axis: [f64; 3] =
                std::array::from_fn(|j| roll.cos() * v[j] + roll.sin() * tangent[j]);
            expected.push(serde_json::json!({"ends":[pair[0].map(|v|v/1000.),pair[1].map(|v|v/1000.)],"axis2":axis}));
        }
        heights.insert(id, z);
        all.push(c);
    }
    let mut entry = stiffness::Library::default().entries[&3].clone();
    entry.width_mm = 300.;
    entry.material.thickness_mm = 800.;
    let entries = all.iter().map(|c| (c.id, entry.clone())).collect();
    let txt = encode(&all, &heights, Some(&entries), None).unwrap();
    assert_eq!(txt.lines, 7);
    assert_eq!(txt.text.matches("_beammat ").count(), 1);
    let commands = txt
        .text
        .lines()
        .filter(|l| l.starts_with("_setproperties Lines[-1]"))
        .collect::<Vec<_>>();
    assert_eq!(commands.len(), expected.len());
    for (command, item) in commands.into_iter().zip(&expected) {
        let parts = command.split_whitespace().collect::<Vec<_>>();
        let axis = [parts[5], parts[7], parts[9]].map(|v| v.parse::<f64>().unwrap());
        for i in 0..3 {
            assert!((axis[i] - item["axis2"][i].as_f64().unwrap()).abs() < 1e-11);
        }
    }
    let py = python::encode(&all, &heights, Some(&entries), None).unwrap();
    assert!(!py.text.contains("NO_CONTROLLERS"));
    assert!(!py.text.contains("__observers"));
    assert_eq!(
        py.text.matches("_exec(\"_setproperties Lines[-1]").count(),
        7
    );
    for (ends, angle) in [([[0.; 3]; 2], 0.), ([[0.; 3], [1., 0., 0.]], f64::NAN)] {
        assert!(beam_axes(&mut String::new(), ends, angle).is_err());
    }
    if let Some(folder) = std::env::var_os("FEM_PLAXIS_ORIENTATION_OUTPUT") {
        let folder = PathBuf::from(folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("orientation.py"), py.text).unwrap();
        std::fs::write(
            folder.join("expected.json"),
            serde_json::to_vec_pretty(&expected).unwrap(),
        )
        .unwrap();
    }
}

/// Explicit opt-in fixture export through the same view preparation as the GUI.
#[test]
#[ignore = "requires FEM_PLAXIS_PROJECT and FEM_PLAXIS_OUTPUT for native PLAXIS QA"]
fn export_saved_project_for_native_plaxis_validation() {
    let source = std::env::var_os("FEM_PLAXIS_PROJECT").unwrap();
    let folder = PathBuf::from(std::env::var_os("FEM_PLAXIS_OUTPUT").unwrap());
    std::fs::create_dir_all(&folder).unwrap();
    let mut app = App::new_project();
    app.load_project_path(source.into()).unwrap();
    // load_project_path already performs Project::validate before applying.
    let project = app.project_snapshot();
    if let Ok(case) = std::env::var("FEM_PLAXIS_LOAD_CASE") {
        app.result_by_combinations = false;
        app.active_load = case.parse().unwrap();
    }
    let txt = app.encode_plaxis_view(ExportTarget::Commands).unwrap();
    let py = app.encode_plaxis_view(ExportTarget::Python).unwrap();
    let direct = app.encode_plaxis_view(ExportTarget::Project).unwrap();
    let native = plaxis_offline_writer::project::encode(&direct.text, "FemOpenings").unwrap();
    let sidecar = folder.join("FemOpenings.p3dat");
    std::fs::create_dir_all(&sidecar).unwrap();
    std::fs::write(sidecar.join("data.plxml"), native.xml).unwrap();
    std::fs::write(
        folder.join("FemOpenings.p3d"),
        plaxis_offline_writer::project::project_history(),
    )
    .unwrap();
    std::fs::write(folder.join("direct.txt"), &direct.text).unwrap();
    std::fs::write(folder.join("model.txt"), &txt.text).unwrap();
    std::fs::write(folder.join("model.py"), &py.text).unwrap();
    std::fs::write(folder.join("model.cmd"), python::launcher()).unwrap();
    std::fs::write(
        folder.join("validated-source.json"),
        serde_json::to_vec_pretty(&project).unwrap(),
    )
    .unwrap();
    let weights = app
        .load_cases
        .iter()
        .map(|c| (c.id, app.displayed_load_factor(c.id).unwrap_or(0.)))
        .collect::<BTreeMap<_, _>>();
    let manifest = serde_json::json!({
        "floors":app.building.floors.len(),"contours":app.contours.len(),
        "surfaces_txt":txt.surfaces,"lines":txt.lines,"loads":txt.loads,
        "plates_p3d":native.plates,"area_loads_p3d":native.area_loads,
        "materials":txt.text.matches("_platemat ").count()+txt.text.matches("_beammat ").count(),
        "combination":app.active_combination,"by_combinations":app.result_by_combinations,
        "variant":app.combination_variant.label(),"weights":weights
    });
    std::fs::write(
        folder.join("rust-export.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    println!("{manifest}");
}
