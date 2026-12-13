use super::*;
fn definition(kind: sections::Kind, positive: bool) -> Definition {
    let mut p = sections::Plane {
        name: "Рабочий вид".into(),
        kind: Some(kind),
        positive,
        alpha_deg: 31.,
        ..Default::default()
    };
    p.set_origin(0, [1200., 2500., 600.]);
    Definition {
        id: 1,
        plane: p,
        depth_mm: 2000.,
    }
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-6, "{a} != {b}");
}
#[test]
fn editing_view_side_defines_camera_and_one_sided_depth_for_all_orientations() {
    for k in sections::Kind::ALL {
        for side in [false, true] {
            let v = definition(k, side);
            let f = v.frame();
            let normal = v.plane.normal(0);
            let sign = if side { 1. } else { -1. };
            near(dot(f.n, normal) * sign, -1.);
            near(dot(f.n, f.u), 0.);
            near(dot(f.n, f.v), 0.);
            let mut state = sections::State::default();
            state.view = Some(v.clips());
            for depth in [-1., 0., 1000., 2000., 2001.] {
                let p = normal.map(|n| n * (v.plane.offset(0) + sign * depth));
                assert_eq!(state.contains(p), (0. ..=2000.).contains(&depth));
            }
            let anchor = [900., 1700., 2400.];
            let target = f.constrain(anchor, [-1000., 3400., -1200.]);
            near(dot(f.n, std::array::from_fn(|i| target[i] - anchor[i])), 0.);
            match k {
                sections::Kind::Xoz => assert_eq!(target[1], anchor[1]),
                sections::Kind::Yoz => assert_eq!(target[0], anchor[0]),
                sections::Kind::Xoy => assert_eq!(target[2], anchor[2]),
                _ => {}
            }
        }
    }
}
#[test]
fn editing_view_camera_handles_large_coordinates_and_preserves_normal() {
    let v = definition(sections::Kind::Xoz, true);
    let f = v.frame();
    let anchor = [1.23456789e8, 4500., 3700.];
    let project = |p: [f64; 3]| {
        (
            egui::pos2(
                (400. + (p[0] - anchor[0]) * 0.1) as f32,
                (300. - (p[2] - anchor[2]) * 0.1) as f32,
            ),
            -p[1],
        )
    };
    let p = f
        .at(&project, anchor, egui::pos2(500., 250.), Rect::EVERYTHING)
        .unwrap();
    assert!((p[0] - anchor[0] - 1000.).abs() < 0.001);
    assert!((p[2] - anchor[2] - 500.).abs() < 0.001);
    assert_eq!(p[1], 4500.);
}
#[test]
fn editing_view_gpu_and_cpu_clips_include_twelve_global_planes_and_view_depth() {
    let v = definition(sections::Kind::VerticalAngle, false);
    let mut s = sections::State::default();
    s.planes = (0..12)
        .map(|_| sections::Plane {
            enabled: true,
            kind: Some(sections::Kind::Xoy),
            offset_mm: -1e6,
            ..Default::default()
        })
        .collect();
    s.view = Some(v.clips());
    let matrix = glam::Mat4::from_rotation_x(0.7) * glam::Mat4::from_rotation_z(0.25);
    let center = [300., 100., 600.];
    let extent = 10000.;
    let clips = s.screen_planes(matrix.to_cols_array_2d(), center, extent);
    assert_eq!(clips.len(), 14);
    let n = v.plane.normal(0);
    for depth in [-10., 10., 1000., 1990., 2010.] {
        let p = n.map(|a| a * (v.plane.offset(0) - depth));
        let q = matrix
            * glam::Vec4::new(
                ((p[0] - center[0]) / extent) as f32,
                ((p[1] - center[1]) / extent) as f32,
                ((p[2] - center[2]) / extent) as f32,
                1.,
            );
        assert_eq!(
            s.contains(p),
            clips
                .iter()
                .all(|c| glam::Vec4::from_array(*c).dot(q) >= -1e-6)
        );
    }
    let restored: sections::State =
        serde_json::from_value(serde_json::to_value(&s).unwrap()).unwrap();
    assert!(restored.view.is_none());
    assert_eq!(restored.planes.len(), 12);
}
#[test]
fn editing_view_saved_project_keeps_definitions_and_excludes_runtime_clipping() {
    let mut app = App::new_project();
    let before = app.contours.clone();
    app.editing_views.data.items = vec![definition(sections::Kind::Xoz, true)];
    let pose = (
        app.spatial.yaw,
        app.spatial.pitch,
        app.spatial.zoom,
        app.spatial.pan,
        app.spatial.enabled,
    );
    app.open_editing_view(1);
    assert!(app.sections.view.is_some());
    assert!(app.selection_all_floors);
    let mut value = serde_json::to_value(app.project_snapshot()).unwrap();
    assert!(value["settings"]["sections"].get("view").is_none());
    assert_eq!(value["settings"]["selection_all_floors"], false);
    let p: project_ui::Project = serde_json::from_value(value.clone()).unwrap();
    let mut restored = App::new_project();
    restored
        .apply_project(p, PathBuf::from("views.slab.zip"))
        .unwrap();
    assert_eq!(restored.editing_views.data.items.len(), 1);
    assert!(restored.sections.view.is_none() && restored.editing_views.active.is_none());
    assert_eq!(restored.contours, before);
    value["settings"]
        .as_object_mut()
        .unwrap()
        .remove("editing_views");
    let p = serde_json::from_value(value).unwrap();
    restored
        .apply_project(p, PathBuf::from("legacy.slab.zip"))
        .unwrap();
    assert!(restored.editing_views.data.items.is_empty());
    app.close_editing_view();
    assert!(!app.selection_all_floors);
    assert_eq!(
        pose,
        (
            app.spatial.yaw,
            app.spatial.pitch,
            app.spatial.zoom,
            app.spatial.pan,
            app.spatial.enabled
        )
    );
    assert_eq!(app.contours, before);
}
#[test]
fn editing_view_rejects_invalid_persisted_definitions() {
    let valid = Data {
        items: vec![definition(sections::Kind::Xoz, true)],
    };
    assert!(valid.validate().is_ok());
    let mut data = valid.clone();
    data.items[0].depth_mm = 0.;
    assert!(data.validate().is_err());
    data = valid.clone();
    data.items[0].plane.base_xy = Some([f64::NAN, 0.]);
    assert!(data.validate().is_err());
    data = valid.clone();
    data.items.push(data.items[0].clone());
    assert!(data.validate().is_err());
}
#[test]
fn editing_view_drag_column_preserves_depth_and_height_and_undo_in_both_directions() {
    for k in [
        sections::Kind::Xoz,
        sections::Kind::Yoz,
        sections::Kind::VerticalAngle,
    ] {
        for side in [true, false] {
            let mut app = App::new_project();
            app.building.enabled = true;
            app.spatial.enabled = true;
            let c:Contour=serde_json::from_value(serde_json::json!({"id":1,"kind":"Column","points":[[1000.,1200.]],"parent":null,"support_open":false,"load":null,"refinement":null,"curves":[]})).unwrap();
            app.contours = vec![c];
            app.next_id = 2;
            app.sync_building_objects();
            app.sync_stiffness_sources();
            let mut view = definition(k, side);
            view.plane.set_origin(0, [1000., 1200., 0.]);
            app.editing_views.data.items = vec![view];
            app.open_editing_view(1);
            app.select_only(Some(1));
            app.history.clear();
            app.snap_settings.geometry_nodes = false;
            app.snap_settings.grid_nodes = false;
            app.snap_settings.nearest = false;
            app.snap_settings.polar = false;
            let original = app.contours.clone();
            let z = app.source_heights(&original[0]);
            let f = app.editing_view_frame().unwrap();
            let project = |p: [f64; 3]| {
                let q = f.coords(p);
                (
                    egui::pos2((400. + q[0] * 0.05) as f32, (450. - q[1] * 0.05) as f32),
                    dot(f.n, p),
                )
            };
            let base = [1000., 1200., z[0]];
            let at = project(base).0;
            let ctx = egui::Context::default();
            let frame = |app: &mut App, events| {
                crate::plan_trace::headless::ui(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800., 600.))),
                        events,
                        ..Default::default()
                    },
                    |root| {
                        egui::CentralPanel::default().show(root, |ui| {
                            let (r, response) = ui.allocate_exact_size(
                                ui.available_size(),
                                egui::Sense::click_and_drag(),
                            );
                            app.spatial_edit(ui, &response, r, &project, &[]);
                        });
                    },
                )
            };
            frame(&mut app, vec![]);
            frame(
                &mut app,
                vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
            assert!(app.drag.is_some(), "drag did not start");
            let end = at + egui::vec2(50., -25.);
            frame(&mut app, vec![egui::Event::PointerMoved(end)]);
            frame(
                &mut app,
                vec![egui::Event::PointerButton {
                    pos: end,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            let d = f.vector([1000., 500.]);
            let c = &app.contours[0];
            assert!((c.points[0][0] - 1000. - d[0]).abs() < 0.1);
            assert!((c.points[0][1] - 1200. - d[1]).abs() < 0.1);
            let moved = app.source_heights(c);
            near(moved[1] - moved[0], z[1] - z[0]);
            assert!((moved[0] - z[0] - 500.).abs() < 0.1);
            near(
                dot(
                    f.n,
                    [
                        c.points[0][0] - 1000.,
                        c.points[0][1] - 1200.,
                        moved[0] - z[0],
                    ],
                ),
                0.,
            );
            assert_eq!(app.history.len(), 1);
            app.undo();
            assert_eq!(app.contours, original);
        }
    }
}
