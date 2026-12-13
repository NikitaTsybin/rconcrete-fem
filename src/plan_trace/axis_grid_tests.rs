use super::*;
use object_properties::{Change, Item};

#[test]
fn axes_render_in_3d_even_without_building_mode_and_respect_visibility() {
    let mut app = App::new_project();
    app.create_axis_grid([0., 0.]).unwrap();
    app.building.enabled = false;
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(700., 600.));
    let project = |p: [f64; 3]| {
        (
            egui::pos2(100. + p[0] as f32 * 0.02, 450. - p[1] as f32 * 0.02),
            0.,
        )
    };
    assert!(!app
        .spatial_source_line_vertices(&project, rect, &[])
        .is_empty());
    app.drawing_visibility.axes = false;
    assert!(app
        .spatial_source_line_vertices(&project, rect, &[])
        .is_empty());
}

#[test]
fn unequal_intervals_numbering_anchor_and_rotation_define_the_original_axis_points() {
    let mut c = Config::default();
    c.x.intervals = vec![6000., 4500., 6000.];
    c.y.intervals = vec![5000., 7000.];
    let lines = c.lines([100., 200.]).unwrap();
    assert_eq!(lines.len(), 7);
    assert_eq!(
        lines.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(),
        vec!["1", "2", "3", "4", "А", "Б", "В"]
    );
    assert_eq!(lines[2].points, [[10600., 200.], [10600., 12200.]]);
    assert_eq!(lines[5].points, [[100., 5200.], [16600., 5200.]]);
    c.anchor = [0.5, 0.5];
    c.angle = 90.;
    let points = c.lines([100., 200.]).unwrap()[0].points;
    for (a, b) in points
        .into_iter()
        .flatten()
        .zip([6100., -8050., -5900., -8050.])
    {
        assert!((a - b).abs() < 1e-8);
    }
    assert_eq!(Series::Latin.mark("Z", 1).unwrap(), "AA");
    assert_eq!(Series::Russian.mark("Я", 1).unwrap(), "АА");
    assert_eq!(Series::Numbers.mark("15", 3).unwrap(), "18");
}

#[test]
fn grid_creation_is_atomic_one_undo_global_and_repeat_does_not_duplicate_axes() {
    let mut app = App::new_project();
    assert_eq!(app.create_axis_grid([0., 0.]).unwrap(), 7);
    let original = app.contours.clone();
    let next = app.next_id;
    let history = app.history.len();
    assert!(original.iter().all(|c| c.kind == Kind::Axis
        && !c.is_mesh_input()
        && c.placement.axis_extension_mm == 2000.));
    app.sync_building_objects();
    assert!(original
        .iter()
        .all(|c| !app.building.contour_floors.contains_key(&c.id)));
    assert_eq!(app.create_axis_grid([0., 0.]).unwrap(), 0);
    assert_eq!(app.contours, original);
    assert_eq!(app.next_id, next);
    assert_eq!(app.history.len(), history);
    assert_eq!(app.bounds(), Some([-2000., -2000., 20000., 14000.]));
    app.mesh_input = original.clone();
    assert_eq!(app.create_axis_grid([100000., 0.]).unwrap(), 7);
    assert_eq!(app.mesh_input, original);
    app.undo();
    assert_eq!(app.contours, original);
    assert_eq!(app.mesh_input, original);
    app.undo();
    assert!(app.contours.is_empty());
}

#[test]
fn bad_parameters_and_locked_axes_leave_project_ids_and_history_untouched() {
    let mut app = App::new_project();
    let next = app.next_id;
    for value in [0., -1., f64::NAN, f64::INFINITY] {
        app.axis_grid.config.x.intervals[0] = value;
        assert!(app.create_axis_grid([0., 0.]).is_err());
        assert!(app.contours.is_empty() && app.history.is_empty());
        assert_eq!(app.next_id, next);
    }
    app.axis_grid.config = Config::default();
    app.axis_grid.config.x.start = "wrong".into();
    assert!(app.create_axis_grid([0., 0.]).is_err());
    app.axis_grid.config = Config::default();
    assert!(app.create_axis_grid([f64::INFINITY, 0.]).is_err());
    app.set_kind_lock(Kind::Axis, true);
    assert!(app.create_axis_grid([0., 0.]).is_err());
    assert!(app.contours.is_empty());
}

#[test]
fn axis_extension_is_display_only_undoable_and_saved_without_changing_points() {
    let diagonal = axes::extend([[0., 0.], [3000., 4000.]], 2000.);
    assert_eq!(diagonal, [[-1200., -1600.], [4200., 5600.]]);
    let mut app = App::new_project();
    app.create_axis_grid([0., 0.]).unwrap();
    let before = app.contours.clone();
    app.mesh_input = before.clone();
    let ids = app
        .contours
        .iter()
        .take(2)
        .map(|c| Item::Contour(c.id))
        .collect::<Vec<_>>();
    app.property_apply(
        &ids,
        Change::AxisExtension(3500.),
        egui::Id::unique("axis_extension_test"),
    );
    for (a, b) in app.contours.iter().zip(&before) {
        assert_eq!(a.points, b.points);
    }
    assert_eq!(app.contours[0].placement.axis_extension_mm, 3500.);
    assert_eq!(app.contours[1].placement.axis_extension_mm, 3500.);
    assert_eq!(app.mesh_input, before);
    let p = [0., -3500.];
    assert!(app.hit_contour(&app.contours[0], p, 0.1));
    app.drawing_visibility.axes = false;
    assert!(!app.hit_contour(&app.contours[0], p, 0.1));
    app.drawing_visibility.axes = true;
    let path = std::env::temp_dir().join(format!("axis-grid-{}.slab.zip", std::process::id()));
    app.write_soil_project(&path).unwrap();
    let mut loaded = App::new_project();
    loaded.load_project_path(path.clone()).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(loaded.contours, app.contours);
    let unchanged = app.contours.clone();
    for value in [-1., f64::NAN, f64::INFINITY] {
        app.property_apply(
            &ids,
            Change::AxisExtension(value),
            egui::Id::unique("axis_extension_bad"),
        );
        assert_eq!(app.contours, unchanged);
    }
    app.undo();
    assert_eq!(app.contours, before);
    assert_eq!(app.mesh_input, before);
    let legacy: model::Placement=serde_json::from_value(serde_json::json!({"slab":{"anchor":"Bottom","offset_mm":0.},"bottom":{"anchor":"Bottom","offset_mm":0.},"top":{"anchor":"Top","offset_mm":0.}})).unwrap();
    assert_eq!(legacy.axis_extension_mm, 2000.);
    if let Some(path) = std::env::var_os("FEM_AXIS_GRID_QA_PROJECT") {
        loaded.write_soil_project(&PathBuf::from(path)).unwrap();
    }
}

#[test]
fn grid_tool_requires_confirmation_previews_without_mutation_and_cancels_cleanly() {
    let mut app = App::new_project();
    app.begin(Kind::Axis);
    app.axis_grid.active = true;
    app.axis_grid.open = true;
    app.sketch_click([50., 70.], false);
    assert!(app.contours.is_empty());
    app.axis_grid.open = false;
    app.axis_grid.placing = true;
    let ctx = egui::Context::default();
    let output = crate::plan_trace::headless::ui(
        &ctx,
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(700., 600.))),
            ..Default::default()
        },
        |root| {
            egui::CentralPanel::default().show(root, |ui| {
                let rect = ui.available_rect_before_wrap();
                app.paint_axis_grid_preview(ui.painter(), rect, [50., 70.], &|p| {
                    (
                        egui::pos2(100. + p[0] as f32 * 0.02, 450. - p[1] as f32 * 0.02),
                        0.,
                    )
                });
            });
        },
    );
    assert!(
        output
            .shapes
            .iter()
            .filter(|s| matches!(s.shape, egui::Shape::Circle(_)))
            .count()
            >= 14
    );
    assert!(app.contours.is_empty() && app.history.is_empty());
    app.sketch_click([50., 70.], false);
    assert_eq!(app.contours.len(), 7);
    app.cancel();
    assert!(!app.axis_grid.active && !app.axis_grid.open && !app.axis_grid.placing);
    let mut c = Config::default();
    c.extension = 0.;
    assert_eq!(
        axes::extend([[1., 2.], [3., 4.]], c.extension),
        [[1., 2.], [3., 4.]]
    );
}
