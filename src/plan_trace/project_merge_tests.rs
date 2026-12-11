use super::*;
use crate::plan_trace::loads;

fn floor(id: u64, z: f64) -> Floor {
    Floor {
        id,
        name: format!("Этаж {id}"),
        elevation_mm: z,
        height_mm: 3000.,
    }
}

fn slab(id: u64, name: &str) -> Contour {
    serde_json::from_value(serde_json::json!({
        "id": id, "name": name, "kind": "Slab", "parent": null, "support_open": false,
        "load": null, "refinement": null, "curves": [],
        "points": [[0,0],[6000,0],[6000,4000],[0,4000]]
    }))
    .unwrap()
}

fn source(app: &App) -> Dialog {
    let p = app.project_snapshot();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file("project.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&serde_json::to_vec(&p).unwrap()).unwrap();
    let p = Project::read_archive(zip.finish().unwrap().into_inner()).unwrap();
    Dialog::new("source.slab.zip".into(), p)
}

#[test]
fn project_merge_matches_ordinal_and_remaps_slab_hole_and_properties() {
    let mut incoming = App::new_project();
    incoming.building.floors = vec![floor(7, 0.), floor(4, -3000.), floor(99, 3000.)];
    incoming.building.active = 7;
    let mut plate = slab(1, "Плита источника");
    plate.placement.slab.offset_mm = -500.;
    let mut hole = slab(2, "Отверстие источника");
    hole.kind = Kind::Hole;
    hole.parent = Some(1);
    hole.points = vec![
        [1000., 1000.],
        [2000., 1000.],
        [2000., 2000.],
        [1000., 2000.],
    ];
    incoming.contours = vec![plate, hole];
    incoming.building.contour_floors = BTreeMap::from([(1, 7), (2, 7)]);
    incoming.sync_stiffness_sources();
    let property = incoming.stiffnesses.assignments[&1];
    incoming
        .stiffnesses
        .entries
        .get_mut(&property)
        .unwrap()
        .material
        .thickness_mm = 450.;

    let mut current = App::new_project();
    current.project_path = Some("current.slab.zip".into());
    current.building.floors = vec![floor(3, 5000.), floor(1, 0.)];
    current.building.active = 1;
    current.contours = vec![slab(1, "Существующая плита")];
    current.building.contour_floors.insert(1, 1);
    let opts = Options {
        categories: BTreeSet::from([Slabs]),
        ..Default::default()
    };
    current
        .merge_fem_project(&source(&incoming).source, &opts)
        .unwrap();
    let plate = &current.contours[1];
    let hole = &current.contours[2];
    assert_ne!(plate.id, 1);
    assert_eq!(current.building.owner(plate.id), 3);
    assert_eq!(current.building.owner(hole.id), 3);
    assert_eq!(hole.parent, Some(plate.id));
    assert_eq!(current.source_heights(plate), [4500.]);
    assert_eq!(
        current
            .stiffnesses
            .resolved_entry(plate.id)
            .unwrap()
            .material
            .thickness_mm,
        450.
    );
    assert_eq!(
        current.project_path.as_deref(),
        Some(Path::new("current.slab.zip"))
    );
    current.undo();
    assert_eq!(current.contours.len(), 1);
    assert_eq!(current.building.floors.len(), 2);
    current.project_snapshot().validate_source().unwrap();
}

#[test]
fn project_merge_elevation_adds_missing_or_skips_and_preserves_existing_height() {
    let mut incoming = App::new_project();
    incoming.building.floors[0] = floor(1, 1500.);
    incoming.contours = vec![slab(1, "Импорт")];
    let incoming = source(&incoming);
    let mut current = App::new_project();
    current.building.floors.push(floor(2, 3000.));
    let mut existing = slab(1, "Существующая");
    existing.placement.slab.anchor = model::LevelAnchor::Top;
    current.contours.push(existing);
    let mut options = Options {
        categories: BTreeSet::from([Slabs]),
        floor_match: FloorMatch::Elevation,
        add_missing: false,
    };
    let summary = current
        .merge_fem_project(&incoming.source, &options)
        .unwrap();
    assert!(summary.contains("пропущено из-за этажей: 1"));
    assert_eq!(current.contours.len(), 1);
    assert!(current.history.is_empty());
    options.add_missing = true;
    current
        .merge_fem_project(&incoming.source, &options)
        .unwrap();
    assert_eq!(current.building.floors.len(), 3);
    assert_eq!(current.source_heights(&current.contours[0]), [3000.]);
    assert_eq!(current.source_heights(&current.contours[1]), [1500.]);
    current.undo();
    assert_eq!(current.building.floors.len(), 2);
    assert_eq!(current.contours[0].placement.slab.offset_mm, 0.);
}

#[test]
fn project_merge_remaps_cases_in_loads_and_combinations_as_one_undo() {
    let mut incoming = App::new_project();
    incoming.load_cases = vec![LoadCase {
        id: 1,
        name: "Ветер источника".into(),
        kind: loads::LoadType::Temporary,
        gamma_f: 1.4,
        gamma_l: 0.2,
    }];
    incoming.combinations = vec![Combination {
        id: 1,
        name: "Ветер РСН".into(),
        coefficients: BTreeMap::from([(1, 0.8)]),
    }];
    let mut load = slab(1, "Ветер X");
    load.kind = Kind::LoadArea;
    load.load = Some(loads::LoadData {
        case_id: 1,
        direction: loads::Direction::X,
        magnitude: Magnitude {
            value: 3.,
            units: ForceUnits::KiloNewton,
        },
        name: "Ветер X".into(),
        closed: true,
        moment: false,
        mesh_constraint: false,
        additive: false,
    });
    incoming.contours.push(load);
    let mut current = App::new_project();
    current.load_cases = vec![LoadCase {
        id: 1,
        name: "Постоянная".into(),
        kind: loads::LoadType::Permanent,
        gamma_f: 1.,
        gamma_l: 1.,
    }];
    current.combinations = vec![Combination::new(1, [1])];
    let options = Options {
        categories: BTreeSet::from([AreaLoads, Combinations]),
        ..Default::default()
    };
    current
        .merge_fem_project(&source(&incoming).source, &options)
        .unwrap();
    let new_case = &current.load_cases[1];
    assert_ne!(new_case.id, 1);
    assert_eq!(new_case.gamma_f, 1.4);
    let load = current.contours[0].load.as_ref().unwrap();
    assert_eq!(load.case_id, new_case.id);
    assert_eq!(load.direction, loads::Direction::X);
    assert_eq!(current.combinations[0].coefficients[&new_case.id], 0.);
    assert_eq!(current.combinations[1].coefficients[&1], 0.);
    assert_eq!(current.combinations[1].coefficients[&new_case.id], 0.8);
    current.undo();
    assert!(current.contours.is_empty());
    assert_eq!(current.load_cases.len(), 1);
    assert_eq!(
        current.combinations[0].coefficients,
        BTreeMap::from([(1, 1.)])
    );
}

#[test]
fn project_merge_imports_underlay_view_dependency_and_can_undo() {
    let view = |id| editing_views::Definition {
        id,
        plane: sections::Plane {
            name: format!("Вид {id}"),
            kind: Some(sections::Kind::Xoz),
            ..Default::default()
        },
        depth_mm: 1000.,
    };
    let mut incoming = App::new_project();
    incoming.editing_views.data.items.push(view(1));
    let drawing = import::from_bytes(b"0\nSECTION\n2\nENTITIES\n0\nLINE\n8\nCAD\n10\n0\n20\n0\n11\n1000\n21\n500\n0\nENDSEC\n0\nEOF\n", "source.dxf").unwrap();
    incoming.underlays.push(Underlay {
        id: 1,
        name: "CAD".into(),
        visible: true,
        transparency: 0.,
        origin: [200., 300.],
        scale: 2.,
        scale_y: None,
        angle_rad: 0.3,
        data: UnderlayData::Dxf(drawing),
    });
    incoming.building.underlay_views.insert(1, 1);
    incoming.building.underlay_offsets.insert(1, 234.);
    incoming.sync_underlays();
    incoming.layers.get_mut("#1 · CAD").unwrap().visible = false;
    let mut current = App::new_project();
    current.editing_views.data.items.push(view(1));
    let options = Options {
        categories: BTreeSet::from([Underlays]),
        ..Default::default()
    };
    current
        .merge_fem_project(&source(&incoming).source, &options)
        .unwrap();
    let underlay = &current.underlays[0];
    assert_eq!(underlay.transform(), incoming.underlays[0].transform());
    assert_eq!(current.building.underlay_views[&underlay.id], 2);
    assert_eq!(current.building.underlay_offsets[&underlay.id], 234.);
    assert!(!current.layers[&format!("#{} · CAD", underlay.id)].visible);
    current.undo();
    assert!(current.underlays.is_empty());
    assert_eq!(current.editing_views.data.items.len(), 1);
    assert!(current.building.underlay_views.is_empty());
}
