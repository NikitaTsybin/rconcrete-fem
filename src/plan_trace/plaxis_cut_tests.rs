use super::*;
use crate::plan_trace::app::current_queue_tests::{load, plate_app, solve};
use crate::plan_trace::loads::Direction;

fn cantilever() -> App {
    let mut app = plate_app();
    app.mesh_size = 1500.;
    let mut floor = app.building.floors[0].clone();
    floor.id = 2;
    floor.elevation_mm = 3000.;
    app.building.floors.push(floor);
    let template = app.contours[0].clone();
    let column = Contour {
        id: 1,
        kind: Kind::Column,
        points: vec![[0., 0.]],
        ..template.clone()
    };
    app.contours = vec![
        column.clone(),
        Contour { id: 2, ..column },
        Contour {
            id: 3,
            kind: Kind::PointRestraint,
            restraint_mask: 63,
            points: vec![[0., 0.]],
            ..template
        },
    ];
    app.building.contour_floors.insert(2, 2);
    app.next_id = 4;
    for (axis, f, m) in [
        (Direction::X, 11., 19.),
        (Direction::Y, -13., 23.),
        (Direction::Z, 17., 29.),
    ] {
        for (value, moment) in [(f, false), (m, true)] {
            load(
                &mut app,
                Kind::LoadPoint,
                axis,
                moment,
                value,
                vec![[0., 0.]],
            );
            app.contours.last_mut().unwrap().placement.slab.offset_mm = 6000.;
        }
    }
    load(
        &mut app,
        Kind::LoadPoint,
        Direction::Y,
        false,
        2.,
        vec![[0., 0.]],
    );
    app.contours.last_mut().unwrap().placement.slab.offset_mm = 3000.;
    app
}

#[test]
fn transfer_matches_cantilever_forces_moments_and_displacements() {
    let mut app = cantilever();
    let scene = solve(&mut app);
    let node = scene
        .xyz
        .iter()
        .position(|p| *p == [0., 0., 3000.])
        .unwrap();
    let full_u = app.analysis.as_ref().unwrap().cases[0]
        .shell
        .as_ref()
        .unwrap()
        .translations_mm[node];
    let actions = app.plaxis_cut_actions(3000., &[(1, 1.)]).unwrap();
    assert_eq!(actions.len(), 1);
    let action = actions.values().next().unwrap();
    for (actual, expected) in action
        .force
        .into_iter()
        .chain(action.moment)
        .zip([11., -13., -17., 58., 56., 29.])
    {
        assert!((actual - expected).abs() < 1e-7, "{actual} != {expected}");
    }
    app.plaxis_cut_floor = Some(2);
    let export = app.encode_plaxis_view(ExportTarget::Project).unwrap();
    assert_eq!(export.lines, 1);
    let native = plaxis_offline_writer::project::encode(&export.text, "CutCantilever").unwrap();
    assert_eq!((native.beams, native.point_loads), (1, 1));
    let point = export
        .text
        .lines()
        .find(|s| s.starts_with("_pointload "))
        .unwrap();
    assert!(point.contains("\"Fy\" -11.000000000"));
    assert!(point.contains("\"Mx\" 58.000000000"));

    app.contours
        .retain(|c| c.id == 1 || c.id == 3 || c.id == 10);
    for (i, axis) in [Direction::X, Direction::Y, Direction::Z]
        .into_iter()
        .enumerate()
    {
        let f = if axis == Direction::Z {
            -action.force[i]
        } else {
            action.force[i]
        };
        for (value, moment) in [(f, false), (action.moment[i], true)] {
            load(
                &mut app,
                Kind::LoadPoint,
                axis,
                moment,
                value,
                vec![[0., 0.]],
            );
            app.contours.last_mut().unwrap().placement.slab.offset_mm = 3000.;
        }
    }
    let reduced_scene = solve(&mut app);
    let node = reduced_scene
        .xyz
        .iter()
        .position(|p| *p == [0., 0., 3000.])
        .unwrap();
    let reduced_u = app.analysis.as_ref().unwrap().cases[0]
        .shell
        .as_ref()
        .unwrap()
        .translations_mm[node];
    for (full, reduced) in full_u.into_iter().zip(reduced_u) {
        assert!((full - reduced).abs() < 1e-7, "{full} != {reduced}");
    }
}

#[test]
fn selected_column_actions_create_a_fixed_combination_and_export_only_selection() {
    use crate::plan_trace::load_combinations::Variant;
    let mut app = cantilever();
    app.load_cases[0].gamma_f = 2.;
    app.load_cases[0].gamma_l = 0.5;
    app.result_by_combinations = true;
    app.combination_variant = Variant::NormativeLong;
    let source_combination = app.active_combination;
    solve(&mut app);
    app.mesh_column_signature = app.column_signature();
    app.sync_combination_result();
    let displacements = app.selected_full_result().unwrap().w_mm.clone();
    app.remember_manual_locks();
    app.set_contour_lock(true);
    app.input_locked = true;
    app.select_ids([2], egui::Modifiers::NONE);
    let message = app.create_reaction_load_case().unwrap();
    assert!(message.contains("Нагрузок 6, узлов 1"));
    assert!(!app.input_locked);
    app.poll_mesh();
    app.poll_analysis();
    app.sync_combination_result();
    assert!(app.fe_mesh.is_some());
    assert!(app.analysis.is_some());
    assert!(app.selected_full_result().is_none());
    assert!(app.combination_error.contains("PLAXIS"));
    let generated = app.load_cases.last().unwrap();
    assert_eq!((generated.gamma_f, generated.gamma_l), (1., 1.));
    let case = generated.id;
    assert_eq!(
        app.combinations
            .iter()
            .find(|c| c.id == source_combination)
            .unwrap()
            .coefficients[&case],
        0.
    );
    let combo = app
        .combinations
        .iter()
        .find(|c| c.id == app.active_combination)
        .unwrap();
    assert_eq!(combo.coefficients[&case], 1.);
    assert!(combo.fixed_variant == Some(Variant::NormativeLong));
    app.combination_variant = Variant::Design;
    assert_eq!(app.displayed_load_factor(1), Some(0.25));
    assert_eq!(app.displayed_load_factor(case), Some(1.));
    assert_eq!(app.view_weights().unwrap(), [(1, 0.25), (case, 1.)]);
    assert!(app
        .contours
        .iter()
        .filter(|c| c.load.as_ref().is_some_and(|l| l.case_id == case))
        .all(|c| app.is_selected(c.id) && app.source_heights(c) == [3000.]));

    // The existing force at the same joint participates only after selection.
    app.select_ids([1], egui::Modifiers::SHIFT);
    let only_new = app
        .encode_plaxis_sources(ExportTarget::Project, true)
        .unwrap();
    assert_eq!((only_new.lines, only_new.loads), (1, 1));
    assert!(only_new.text.contains("\"Fy\" -3.250000000"));
    assert!(!only_new.text.contains("FEM Column ID 2"));
    assert!(!only_new
        .text
        .contains("_pointload (0.000000000 0.000000000 6.000000000)"));
    app.select_ids([10], egui::Modifiers::SHIFT);
    let selected = app
        .encode_plaxis_sources(ExportTarget::Project, true)
        .unwrap();
    assert!(selected
        .text
        .contains("\"Fx\" 2.750000000 \"Fy\" -2.750000000"));
    assert!(selected.text.contains("\"Fz\" -4.250000000"));
    assert!(selected
        .text
        .contains("\"Mx\" 14.500000000 \"My\" 14.000000000 \"Mz\" 7.250000000"));
    let native =
        plaxis_offline_writer::project::encode(&selected.text, "SelectedCantilever").unwrap();
    assert_eq!((native.beams, native.point_loads), (1, 1));
    if let Some(path) = std::env::var_os("FEM_PLAXIS_QA_DIR") {
        let path = std::path::PathBuf::from(path);
        write_native(&path, "SelectedCantilever", &native);
        std::fs::write(path.join("SelectedCantilever.txt"), &selected.text).unwrap();
    }
    assert!(app.undo_contour_edit());
    app.poll_analysis();
    app.combination_variant = Variant::NormativeLong;
    app.sync_combination_result();
    assert!(app.fe_mesh.is_some());
    assert_eq!(app.selected_full_result().unwrap().w_mm, displacements);
    assert_eq!(app.load_cases.len(), 1);
    assert_eq!(app.active_combination, source_combination);
    assert!(!app
        .contours
        .iter()
        .any(|c| c.load.as_ref().is_some_and(|l| l.case_id == case)));
}

#[test]
fn transfer_keeps_original_combinations_but_never_supplies_missing_results() {
    let mut app = cantilever();
    app.result_by_combinations = true;
    let original = app.active_combination;
    solve(&mut app);
    app.mesh_column_signature = app.column_signature();
    app.select_ids([2], egui::Modifiers::NONE);
    app.loads_locked = true;
    app.remember_manual_locks();
    assert!(app
        .create_reaction_load_case()
        .unwrap_err()
        .contains("заблокированы"));
    app.loads_locked = false;
    app.remember_load_lock_choice(false);
    for _ in 0..2 {
        app.active_combination = original;
        app.sync_combination_result();
        assert!(app.selected_full_result().is_some());
        app.select_ids([2], egui::Modifiers::NONE);
        app.create_reaction_load_case().unwrap();
        app.poll_mesh();
        app.poll_analysis();
        assert!(app.analysis.is_some());
        app.sync_combination_result();
        assert!(app.selected_full_result().is_none());
    }
    assert_eq!(app.analysis.as_ref().unwrap().cases.len(), 1);
    assert_eq!(app.load_cases.len(), 3);
    app.active_combination = original;
    app.sync_combination_result();
    assert!(app.selected_full_result().is_some());
    app.contours
        .iter_mut()
        .filter_map(|c| c.load.as_mut())
        .find(|l| l.case_id == 1)
        .unwrap()
        .magnitude
        .value += 1.;
    app.poll_analysis();
    assert!(app.analysis.is_none());
}

#[test]
fn stacked_selected_columns_transfer_once_at_bottom_of_stack() {
    let mut app = cantilever();
    app.result_by_combinations = true;
    solve(&mut app);
    app.select_ids([1, 2], egui::Modifiers::NONE);
    app.create_reaction_load_case().unwrap();
    let mut values = [0.; 6];
    for c in app.contours.iter().filter(|c| app.is_selected(c.id)) {
        assert_eq!(app.source_heights(c), [0.]);
        let l = c.load.as_ref().unwrap();
        values[l.direction.index() + 3 * usize::from(l.moment)] = l.magnitude.value;
    }
    for (actual, expected) in values.into_iter().zip([11., -11., 17., 91., 89., 29.]) {
        assert!((actual - expected).abs() < 1e-7, "{actual} != {expected}");
    }
}

#[test]
fn plaxis_exports_horizontal_pressure_line_and_point_moments() {
    let mut app = plate_app();
    load(
        &mut app,
        Kind::LoadArea,
        Direction::X,
        false,
        12.,
        vec![[0., 0.], [10000., 0.], [10000., 8000.], [0., 8000.]],
    );
    load(
        &mut app,
        Kind::LoadLine,
        Direction::Y,
        false,
        7.,
        vec![[1000., 1000.], [9000., 1000.]],
    );
    load(
        &mut app,
        Kind::LoadLine,
        Direction::NormalXoy,
        false,
        2.,
        vec![[9000., 1000.], [1000., 1000.]],
    );
    load(
        &mut app,
        Kind::LoadPoint,
        Direction::Z,
        true,
        23.,
        vec![[2000., 3000.]],
    );
    load(
        &mut app,
        Kind::LoadPoint,
        Direction::X,
        false,
        17.,
        vec![[2000., 3000.]],
    );
    let export = app.encode_plaxis_view(ExportTarget::Project).unwrap();
    assert!(export
        .text
        .contains("\"sigx\" 12.000000000 \"sigz\" 0.000000000"));
    assert!(export.text.contains("\"qy_start\" 5.000000000"));
    assert!(export.text.contains("\"qy_end\" 5.000000000"));
    assert!(export
        .text
        .contains("\"Fx\" 17.000000000 \"Fz\" 0.000000000 \"Mz\" 23.000000000"));
    let native = plaxis_offline_writer::project::encode(&export.text, "VectorLoads").unwrap();
    assert_eq!(
        (native.area_loads, native.line_loads, native.point_loads),
        (1, 1, 1)
    );
    let python = app.encode_plaxis_view(ExportTarget::Python).unwrap();
    assert!(python.text.contains(r#"\"Mz\" 23.000000000"#));
    if let Some(path) = std::env::var_os("FEM_PLAXIS_QA_DIR") {
        let path = std::path::PathBuf::from(path);
        std::fs::write(path.join("vector-commands.txt"), export.text).unwrap();
        std::fs::write(path.join("VectorLoads.py"), python.text).unwrap();
        write_native(&path, "VectorLoads", &native);
    }
}

fn write_native(
    path: &std::path::Path,
    name: &str,
    model: &plaxis_offline_writer::project::Project,
) {
    let data = path.join(format!("{name}.p3dat"));
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("data.plxml"), &model.xml).unwrap();
    std::fs::write(
        path.join(format!("{name}.p3d")),
        plaxis_offline_writer::project::project_history(),
    )
    .unwrap();
}

#[test]
#[ignore = "Requires a local multi-storey project and an output directory"]
fn plaxis_cut_local_building() {
    let path = std::env::var_os("FEM_PLAXIS_CUT_FIXTURE").unwrap().into();
    let output = std::path::PathBuf::from(std::env::var_os("FEM_PLAXIS_QA_DIR").unwrap());
    let mut app = App::default();
    app.load_project_path(path).unwrap();
    app.result_by_combinations = true;
    app.active_combination = app.combinations[0].id;
    app.combination_variant = crate::plan_trace::load_combinations::Variant::NormativeLong;
    let started = std::time::Instant::now();
    let scene = solve(&mut app);
    println!(
        "solve {:.3} s, {} nodes",
        started.elapsed().as_secs_f64(),
        scene.xyz.len()
    );
    let full = app.encode_plaxis_view(ExportTarget::Project).unwrap();
    app.plaxis_cut_floor = Some(5);
    let z = app.plaxis_cut_level().unwrap().unwrap();
    let started = std::time::Instant::now();
    let actions = app
        .plaxis_cut_actions(z, &app.view_weights().unwrap())
        .unwrap();
    println!(
        "{} ({:.3} s)",
        cut::caption(z, &actions),
        started.elapsed().as_secs_f64()
    );
    let reduced = app.encode_plaxis_view(ExportTarget::Project).unwrap();
    assert!(reduced.surfaces < full.surfaces);
    assert!(reduced.lines <= full.lines);
    assert!(!actions.is_empty());
    println!(
        "Full geometry {} surfaces, {} lines, {} loads; reduced {} surfaces, {} lines, {} loads",
        full.surfaces, full.lines, full.loads, reduced.surfaces, reduced.lines, reduced.loads
    );
    let donors = app
        .contours
        .iter()
        .filter(|c| {
            matches!(c.kind, Kind::Support | Kind::Column)
                && (app.source_heights(c)[0] - z).abs() < 1e-4
        })
        .map(|c| c.id)
        .collect::<Vec<_>>();
    let retained = app
        .contours
        .iter()
        .filter(|c| {
            matches!(
                c.kind,
                Kind::Slab
                    | Kind::Support
                    | Kind::Column
                    | Kind::Beam
                    | Kind::LoadPoint
                    | Kind::LoadLine
                    | Kind::LoadArea
            ) && app.source_heights(c).iter().all(|h| *h <= z + 1e-4)
        })
        .map(|c| c.id)
        .collect::<Vec<_>>();
    app.select_ids(donors, egui::Modifiers::NONE);
    println!("{}", app.create_reaction_load_case().unwrap());
    app.select_ids(retained, egui::Modifiers::SHIFT);
    let selected = app
        .encode_plaxis_sources(ExportTarget::Project, true)
        .unwrap();
    assert_eq!(
        (selected.surfaces, selected.lines, selected.loads),
        (reduced.surfaces, reduced.lines, reduced.loads)
    );
    for (name, export) in [
        ("FullBuilding", full),
        ("CutBuilding", reduced),
        ("SelectedBuilding", selected),
    ] {
        let native = plaxis_offline_writer::project::encode(&export.text, name).unwrap();
        write_native(&output, name, &native);
        std::fs::write(output.join(format!("{name}.txt")), export.text).unwrap();
    }
}
