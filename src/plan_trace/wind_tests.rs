use super::*;
fn slab(id: u64, z: f64) -> Contour {
    let mut c:Contour=serde_json::from_value(serde_json::json!({"id":id,"kind":"Slab","points":[[0,0],[20000,0],[20000,10000],[0,10000]],"curves":[],"parent":null,"support_open":false,"load":null,"refinement":null})).unwrap();
    c.placement.slab.offset_mm = z;
    c.placement.receives_wind = true;
    c
}
fn fixture() -> App {
    let mut app = App::new_project();
    app.building.enabled = true;
    app.contours = (0..4).map(|i| slab(i + 1, i as f64 * 3000.)).collect();
    app.next_id = 5;
    app.sync_building_objects();
    app.rebuild_index();
    app
}
fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-8 * (1. + b.abs()), "{a} != {b}");
}

#[test]
fn normative_tables_and_ze_branches_match_sp20_including_low_height_interpolation() {
    close(Terrain::A.k(5.), 0.75);
    close(Terrain::A.k(7.5), 0.875);
    close(Terrain::A.k(10.), 1.);
    close(Terrain::B.k(7.5), 0.575);
    close(Terrain::C.k(7.5), 0.4);
    close(Terrain::B.k(20.), 0.65 * 2_f64.powf(0.4));
    let b = Structure::Building;
    close(b.ze(8., 10., 4.), 8.);
    close(b.ze(15., 10., 4.), 10.);
    close(b.ze(15., 10., 5.), 15.);
    close(b.ze(40., 10., 5.), 10.);
    close(b.ze(40., 10., 20.), 20.);
    close(b.ze(40., 10., 30.), 40.);
    close(Structure::Tower.ze(40., 10., 3.), 3.);
    let mut s = Settings::default();
    s.structure = Structure::Tower;
    s.coefficient = 1.;
    close(
        norm::integral(&s, 9., 10., 0., 10.),
        0.23 * (0.5 * 5. + (0.5 + 0.65) / 2. * 5.),
    );
    s.structure = b;
    // H<=d: constant normative pressure at ze=H, integrated over 9 metres.
    close(norm::integral(&s, 9., 10., 0., 9.), 0.23 * 0.62 * 9.);
    // Discontinuous ze at H-d: integrate the two constant segments separately.
    close(
        norm::integral(&s, 15., 10., 0., 15.),
        0.23 * (0.65 * 5. + Terrain::B.k(15.) * 10.),
    );
}
#[test]
fn bands_and_force_projection_match_the_reference_scheme_in_all_four_directions() {
    let app = fixture();
    let plan = app.wind_plan().unwrap();
    assert_eq!(plan.rows.len(), 3);
    assert_eq!(plan.items.len(), 12);
    for (row, (a, b)) in plan.rows.iter().zip([(0., 4.5), (4.5, 7.5), (7.5, 9.)]) {
        close(row.from, a);
        close(row.to, b);
        close(row.q[0], 0.23 * 0.62 * 1.3 * (b - a));
    }
    let fx = 0.23 * 0.62 * 1.3 * 1.4 * 9. * 10.;
    close(plan.forces[0], fx);
    close(plan.forces[1], -fx);
    close(plan.forces[2], 2. * fx);
    close(plan.forces[3], -2. * fx);
    assert!(plan.items.iter().all(|i| i.source != 1)); // Ground-level plate receives no facade band.
    for i in &plan.items {
        let a = i.axis / 2;
        let coordinate = if i.axis % 2 == 0 {
            0.
        } else if a == 0 {
            20000.
        } else {
            10000.
        };
        close(i.points[0][a], coordinate);
        close(i.points[1][a], coordinate);
        assert_eq!(i.q.is_sign_positive(), i.axis % 2 == 0);
    }
}

#[test]
fn wind_selection_exposes_the_correct_component_in_the_linear_mosaic() {
    use crate::plan_trace::{load_combinations::Variant, loads::Direction};
    let mut app = fixture();
    if let Some(path) = std::env::var_os("MINI_FEM_WIND_PROJECT") {
        app.load_project_path(path.into()).unwrap();
        app.loads_locked = false;
        for c in app.contours.iter_mut().filter(|c| c.kind == Kind::Slab) {
            c.placement.receives_wind = true;
        }
    }
    app.spatial.enabled = true;
    app.wind.data.settings.directions = [true; 4];
    app.show_loads = false;
    app.combination_variant = Variant::NormativeLong;
    app.result_field = 7;
    app.assign_wind().unwrap();
    assert!(app.combination_variant == Variant::Normative);
    assert!(app.show_loads);
    assert_eq!(app.result_field, 8);
    app.fe_mesh = Some(
        crate::plan_trace::building_mesh::generate(
            &app.contours,
            1200.,
            app.building_layout().unwrap(),
            Default::default(),
        )
        .unwrap(),
    );
    app.show_results = true;
    for (axis, direction) in [Direction::X, Direction::X, Direction::Y, Direction::Y]
        .into_iter()
        .enumerate()
    {
        app.show_wind_case(axis).unwrap();
        assert_eq!(app.load_result_direction, direction);
        app.sync_source_view();
        let rendered = app.load_mosaic_shapes();
        assert!(!rendered.is_empty(), "{}", LABELS[axis]);
        assert!(rendered
            .iter()
            .all(|shape| shape.value.is_sign_positive() == (axis % 2 == 0)));
    }
}
#[test]
fn unmarked_plates_never_receive_loads_and_single_receiver_collects_the_complete_height() {
    let mut app = fixture();
    for c in &mut app.contours {
        c.placement.receives_wind = c.id == 4;
    }
    let plan = app.wind_plan().unwrap();
    assert_eq!(plan.rows.len(), 1);
    close(plan.rows[0].from, 0.);
    close(plan.rows[0].to, 9.);
    assert!(plan.items.iter().all(|i| i.source == 4));
    app.contours[3].placement.receives_wind = false;
    assert!(app.wind_plan().is_err());
}
#[test]
fn front_envelope_does_not_double_load_overlapping_or_adjacent_slabs() {
    let mut app = fixture();
    let expected = app.wind_plan().unwrap().forces;
    let mut duplicate = app.contours[1].clone();
    duplicate.id = 5;
    app.contours.push(duplicate);
    let plan = app.wind_plan().unwrap();
    assert_eq!(plan.items.len(), 12);
    assert!(plan.items.iter().all(|i| i.source != 5));
    for a in 0..4 {
        close(plan.forces[a], expected[a]);
    }
    // Split the same floor plan into two physical slabs along X.
    app.contours[1].points = vec![[0., 0.], [10000., 0.], [10000., 10000.], [0., 10000.]];
    app.contours[4].points = vec![
        [10000., 0.],
        [20000., 0.],
        [20000., 10000.],
        [10000., 10000.],
    ];
    let plan = app.wind_plan().unwrap();
    for a in 0..4 {
        close(plan.forces[a], expected[a]);
    }
    // Sloping front: equivalent pressure is scaled by projected rather than edge length.
    app.contours.truncate(4);
    app.contours[1].points = vec![[0., 0.], [20000., 0.], [10000., 10000.]];
    let plan = app.wind_plan().unwrap();
    for a in 0..4 {
        close(plan.forces[a], expected[a]);
    }
}
#[test]
fn assignment_is_idempotent_undoable_and_does_not_erase_manual_loads_or_duplicate_managed_copies() {
    let mut app = fixture();
    let before = app.contours.clone();
    let cases = app.load_cases.len();
    let depth = app.history.len();
    app.assign_wind().unwrap();
    assert_eq!(app.contours.len(), 16);
    assert_eq!(app.load_cases.len(), cases + 4);
    assert_eq!(app.history.len(), depth + 1);
    for o in &app.wind.data.owned {
        let c = app.contours.iter().find(|c| c.id == o.id).unwrap();
        assert_eq!(
            c.placement.slab,
            app.contours
                .iter()
                .find(|c| c.id == o.source)
                .unwrap()
                .placement
                .slab
        );
        assert!(c.placement.automatic_wind && c.load.as_ref().unwrap().mesh_constraint);
        close(
            app.load_cases
                .iter()
                .find(|c| c.id == o.case)
                .unwrap()
                .gamma_f,
            1.4,
        );
    }
    let owned = app.wind.data.owned.clone();
    let contours = app.contours.clone();
    app.assign_wind().unwrap();
    assert_eq!(app.contours, contours);
    assert_eq!(app.wind.data.owned, owned);
    assert_eq!(app.history.len(), depth + 1);
    app.undo();
    assert_eq!(app.contours, before);
    assert_eq!(app.load_cases.len(), cases);
    assert!(app.wind.data.owned.is_empty());
    app.assign_wind().unwrap();
    let source = app
        .contours
        .iter()
        .find(|c| c.placement.automatic_wind)
        .unwrap()
        .clone();
    let mut copy = source.clone();
    copy.id = app.next_id;
    app.next_id += 1;
    app.contours.push(copy);
    let mut manual = source;
    manual.id = app.next_id;
    app.next_id += 1;
    manual.placement.automatic_wind = false;
    manual.load.as_mut().unwrap().case_id = 1;
    let manual_id = manual.id;
    app.contours.push(manual.clone());
    app.assign_wind().unwrap();
    assert_eq!(app.contours.len(), 17);
    assert_eq!(
        app.contours
            .iter()
            .filter(|c| c.placement.automatic_wind)
            .count(),
        12
    );
    assert_eq!(
        app.contours.iter().find(|c| c.id == manual_id).unwrap(),
        &manual
    );
    app.remove_wind().unwrap();
    assert_eq!(app.contours.len(), 5);
    assert!(app.contours.iter().any(|c| c.id == manual_id));
}
#[test]
fn invalid_parameters_and_locked_wind_never_commit_partial_cases_or_geometry() {
    let mut app = fixture();
    let before = app.contours.clone();
    let n = app.load_cases.len();
    app.wind.data.settings.height_m = 301.;
    assert!(app.assign_wind().is_err());
    assert_eq!(app.contours, before);
    assert_eq!(app.load_cases.len(), n);
    app.wind.data.settings.height_m = 0.;
    app.assign_wind().unwrap();
    let id = app.wind.data.owned[0].id;
    app.contours
        .iter_mut()
        .find(|c| c.id == id)
        .unwrap()
        .placement
        .movement_locked = true;
    let before = app.contours.clone();
    let ids = app.wind.data.owned.clone();
    app.wind.data.settings.coefficient = 1.5;
    assert!(app.assign_wind().is_err());
    assert_eq!(app.contours, before);
    assert_eq!(app.wind.data.owned, ids);
}
#[test]
fn receiver_property_is_persistent_opt_in_and_linked_without_invalidating_the_mesh() {
    use super::super::object_properties::{Change, Item as PropertyItem};
    let mut app = fixture();
    app.contours.truncate(1);
    app.contours[0].placement.receives_wind = false;
    app.building.floors.push(building::Floor {
        id: 2,
        name: "Этаж 2".into(),
        elevation_mm: 3000.,
        height_mm: 3000.,
    });
    app.sync_building_objects();
    app.replicate_contours_to_floors(&[1], &BTreeSet::from([1, 2]))
        .unwrap();
    let before = app.contours.clone();
    app.mesh_input = before.clone();
    let depth = app.history.len();
    app.property_apply(
        &[PropertyItem::Contour(1)],
        Change::ReceivesWind(true),
        egui::Id::unique("receives_wind"),
    );
    app.sync_building_objects();
    assert!(app.contours.iter().all(|c| c.placement.receives_wind));
    assert!(!app.mesh_input.is_empty());
    assert!(model::same_mesh_input(&app.mesh_input, &app.contours));
    assert_eq!(app.history.len(), depth + 1);
    app.undo();
    assert_eq!(app.contours, before);
    let json = serde_json::to_value(&before[0]).unwrap();
    let legacy: Contour = serde_json::from_value(json).unwrap();
    assert!(!legacy.placement.receives_wind);
}
#[test]
fn tall_building_matches_independent_user_python_reference_with_sampling_tolerance() {
    // verification/compare_mean_wind.py executes only AST-extracted original functions.
    // Differences come from its 0.2 m interpolation across ze discontinuities.
    let mut app = fixture();
    let mut levels = vec![0., 5.5, 9.1];
    for _ in 0..15 {
        levels.push(levels.last().unwrap() + 3.);
    }
    levels.push(levels.last().unwrap() + 4.2);
    app.contours = levels
        .iter()
        .enumerate()
        .map(|(i, z)| {
            let mut c = slab(i as u64 + 1, z * 1000.);
            c.points = vec![[0., 0.], [40000., 0.], [40000., 20000.], [0., 20000.]];
            c
        })
        .collect();
    app.sync_building_objects();
    let plan = app.wind_plan().unwrap();
    assert_eq!(plan.rows.len(), 18);
    for (actual, expected) in [
        (plan.forces[0], 516.0757024064769),
        (plan.forces[2], 1228.0290454875874),
    ] {
        assert!(
            (actual / expected - 1.).abs() < 0.001,
            "{actual} versus Python {expected}"
        );
        println!(
            "Exact {actual:.9} kN; original Python {expected:.9} kN; difference {:.6}%",
            100. * (actual / expected - 1.)
        );
    }
}
#[test]
fn saved_project_preserves_receivers_settings_and_managed_loads_for_duplicate_free_refresh() {
    let mut app = fixture();
    app.assign_wind().unwrap();
    let data = app.wind.data.clone();
    let before = app.contours.clone();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("mini-fem-wind-{stamp}.slab.zip"));
    app.write_soil_project(&path).unwrap();
    if let Some(qa_path) = std::env::var_os("FEM_WIND_QA_PROJECT") {
        std::fs::copy(&path, qa_path).unwrap();
    }
    let mut loaded = App::new_project();
    loaded.load_project_path(path.clone()).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(loaded.wind.data, data);
    for (actual, expected) in loaded.contours.iter().zip(&before) {
        let mut normalized = actual.clone();
        if let (Some(a), Some(b)) = (&mut normalized.load, &expected.load) {
            close(a.magnitude.value, b.magnitude.value);
            a.magnitude.value = b.magnitude.value;
        }
        assert_eq!(&normalized, expected);
    }
    let saved = loaded.contours.clone();
    let depth = loaded.history.len();
    loaded.assign_wind().unwrap();
    assert_eq!(loaded.contours, saved);
    assert_eq!(loaded.history.len(), depth);
}
