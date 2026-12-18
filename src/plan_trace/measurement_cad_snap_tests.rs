use super::*;
use crate::plan_trace::underlay::{Data, Underlay};
fn fixture() -> App {
    let mut app = App::new_project();
    app.building.enabled = true;
    app.spatial.enabled = true;
    app.building.floors[0].elevation_mm = 3000.;
    let drawing=crate::plan_trace::import::from_bytes(b"0\nSECTION\n2\nENTITIES\n0\nLINE\n8\nCAD\n10\n0\n20\n0\n11\n1000\n21\n500\n0\nENDSEC\n0\nEOF\n","measure.dxf").unwrap();
    app.underlays.push(Underlay {
        id: 17,
        name: "CAD".into(),
        visible: true,
        transparency: 0.,
        origin: [200., 300.],
        scale: 1.5,
        scale_y: Some(2.),
        angle_rad: 0.35,
        data: Data::Dxf(drawing),
    });
    app.sync_underlays();
    app.building.underlay_offsets.insert(17, 500.);
    app.measurements.active = true;
    app
}
fn click_points(app: &mut App, worlds: [[f64; 3]; 2], project: impl Fn([f64; 3]) -> (Pos2, f64)) {
    let ctx = egui::Context::default();
    let projected = worlds.map(&project);
    let frame = |app: &mut App, events| {
        let _ = crate::plan_trace::headless::ui(
            &ctx,
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1000., 800.))),
                events,
                ..Default::default()
            },
            |root| {
                egui::CentralPanel::default().show(root, |ui| {
                    let (rect, response) =
                        ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
                    app.spatial_measurements(
                        ui, &response, rect, &project, &projected, &projected, None, true,
                    );
                });
            },
        );
    };
    frame(app, vec![]);
    for world in worlds {
        let pos = project(world).0;
        frame(app, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(
                app,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                }],
            );
        }
    }
}
#[test]
fn cad_midpoint_is_independent_of_nodes_and_nearest_on_plan_and_in_space() {
    let mut app = fixture();
    app.snap_settings.geometry_nodes = false;
    app.snap_settings.nearest = false;
    app.snap_settings.grid_nodes = false;
    app.snap_settings.midpoint = true;
    let [x, y] = app.underlays[0].point([500., 250.]);
    app.camera.zoom = 1.;
    let p = app.snap([x + 3., y], None).unwrap().point;
    assert!((p[0] - x).hypot(p[1] - y) < 1e-8);
    let project = |[x, y, z]: [f64; 3]| (egui::pos2(x as f32, y as f32), z);
    let pointer = project([x + 3., y, 3500.]).0;
    let rect = Rect::from_center_size(pointer, egui::vec2(400., 400.));
    let hit = |app: &App| app.spatial_vertex_snap(pointer, &project, &[], rect, None);
    let [sx, sy, sz] = hit(&app).unwrap().1;
    assert!((sx - x).hypot(sy - y) < 1e-8 && sz == 3500.);
    app.snap_settings.midpoint = false;
    assert!(hit(&app).is_none());
    assert!(app.snap([x, y], None).is_none());
}
#[test]
fn measurement_cad_snap_picks_actual_transformed_xyz_on_floor() {
    let mut app = fixture();
    let transform = app.underlays[0].transform();
    let nodes = app.underlay_view_nodes(&app.underlays[0]);
    let worlds = [nodes[0], nodes[1]];
    click_points(&mut app, worlds, |[x, y, z]| {
        (
            egui::pos2(
                (100. + 0.08 * x + 0.03 * y) as f32,
                (700. - 0.04 * y - 0.08 * z) as f32,
            ),
            z,
        )
    });
    assert_eq!(app.measurements.spatial_draft, worlds);
    assert_eq!(worlds[0][2], 3500.);
    assert_eq!(app.underlays[0].transform(), transform);
}
#[test]
fn measurement_cad_snap_uses_view_plane_and_respects_hidden_layers() {
    let mut app = fixture();
    app.editing_views.data.items = vec![editing_views::Definition {
        id: 1,
        plane: sections::Plane {
            kind: Some(sections::Kind::Xoz),
            name: "Section".into(),
            positive: true,
            offset_mm: 1500.,
            ..Default::default()
        },
        depth_mm: 3000.,
    }];
    app.open_editing_view(1);
    app.building.underlay_views.insert(17, 1);
    app.building.underlay_offsets.insert(17, 100.);
    app.measurements.active = true;
    let nodes = app.underlay_view_nodes(&app.underlays[0]);
    let worlds = [nodes[0], nodes[1]];
    let f = app.editing_view_frame().unwrap();
    click_points(&mut app, worlds, |p| {
        let uv = f.coords(p);
        (
            egui::pos2((100. + 0.1 * uv[0]) as f32, (700. - 0.1 * uv[1]) as f32),
            p[1],
        )
    });
    assert_eq!(app.measurements.spatial_draft, worlds);
    assert!(worlds.iter().all(|p| (p[1] - 1600.).abs() < 1e-9));
    app.layers.get_mut("#17 · CAD").unwrap().visible = false;
    assert!(app.underlay_view_nodes(&app.underlays[0]).is_empty());
}

#[test]
fn measurement_cad_snap_x_dimension_offsets_up_and_down_on_xoz_view() {
    let mut app = fixture();
    app.editing_views.data.items = vec![editing_views::Definition {
        id: 1,
        plane: sections::Plane {
            kind: Some(sections::Kind::Xoz),
            positive: true,
            offset_mm: 1500.,
            ..Default::default()
        },
        depth_mm: 5000.,
    }];
    app.open_editing_view(1);
    app.building.underlay_views.insert(17, 1);
    app.building.underlay_offsets.insert(17, 100.);
    app.measurements.active = true;
    app.measurements.locks.set(1, true);
    app.measurements.locks.set(2, true);
    let nodes = app.underlay_view_nodes(&app.underlays[0]);
    let raw = [nodes[0], nodes[1]];
    let f = app.editing_view_frame().unwrap();
    let project = |p| {
        let uv = f.coords(p);
        (
            egui::pos2((100. + uv[0] * 0.1) as f32, (700. - uv[1] * 0.1) as f32),
            p[1],
        )
    };
    for offset in [600., -450.] {
        click_points(&mut app, raw, &project);
        let mut target = raw[0];
        target[0] = (raw[0][0] + raw[1][0]) * 0.5;
        target[2] += offset;
        click_points(&mut app, [target, target], &project);
        let m = app.measurements.items.last().unwrap();
        let s = m.spatial.as_ref().unwrap().shift;
        assert!(s[0].abs() < 1e-8 && s[1].abs() < 1e-8);
        assert!((s[2] - offset).abs() < 0.01, "shift {s:?}, wanted {offset}");
        assert_eq!(m.xyz(), [raw[0], [raw[1][0], raw[0][1], raw[0][2]]]);
        app.measurements.spatial_draft.clear();
    }
}

#[test]
fn measurement_picks_nearest_point_on_rotated_cad_segment_on_view() {
    let mut app = fixture();
    app.editing_views.data.items = vec![editing_views::Definition {
        id: 1,
        plane: sections::Plane {
            kind: Some(sections::Kind::Xoz),
            positive: true,
            offset_mm: 1500.,
            ..Default::default()
        },
        depth_mm: 3000.,
    }];
    app.open_editing_view(1);
    app.building.underlay_views.insert(17, 1);
    app.building.underlay_offsets.insert(17, 100.);
    app.snap_settings.geometry_nodes = false;
    app.measurements.active = true;
    let nodes = app.underlay_view_nodes(&app.underlays[0]);
    let [a, b] = [nodes[0], nodes[1]];
    let expected = [0.3, 0.7].map(|t| std::array::from_fn(|i| a[i] + t * (b[i] - a[i])));
    let length = (b[0] - a[0]).hypot(b[2] - a[2]);
    let dx = 40. * (b[2] - a[2]) / length;
    let dz = 40. * (a[0] - b[0]) / length;
    let hovered = expected.map(|[x, y, z]| [x + dx, y, z + dz]);
    let project = |[x, y, z]: [f64; 3]| {
        (
            egui::pos2((300. + x * 0.1) as f32, (650. - z * 0.1) as f32),
            y,
        )
    };
    click_points(&mut app, hovered, project);
    for (p, want) in app.measurements.spatial_draft.iter().zip(expected) {
        assert!(
            (0..3).all(|i| (p[i] - want[i]).abs() < 0.01),
            "{p:?}, expected {want:?}"
        );
    }
    assert_eq!(app.measurements.spatial_draft.len(), 2);
    app.measurements.spatial_draft.clear();
    app.layers.get_mut("#17 · CAD").unwrap().visible = false;
    click_points(&mut app, hovered, project);
    assert!((app.measurements.spatial_draft[0][0] - hovered[0][0]).abs() < 0.01);
}

#[test]
fn measurement_polar_snap_uses_first_point_on_vertical_view() {
    let mut app = App::new_project();
    app.editing_views.data.items = vec![editing_views::Definition {
        id: 1,
        plane: sections::Plane {
            kind: Some(sections::Kind::Xoz),
            positive: true,
            offset_mm: 1000.,
            ..Default::default()
        },
        depth_mm: 3000.,
    }];
    app.open_editing_view(1);
    app.measurements.active = true;
    app.snap_settings.polar = true;
    app.snap_settings.nearest = false;
    let project = |[x, y, z]: [f64; 3]| {
        (
            egui::pos2((200. + x * 0.1) as f32, (500. - z * 0.1) as f32),
            y,
        )
    };
    let a = [300., 1000., 100.];
    click_points(&mut app, [a, [1300., 1000., 134.]], project);
    let p = app.measurements.spatial_draft[1];
    assert!(
        (p[0] - 1300.).abs() < 0.01 && p[1] == a[1] && (p[2] - a[2]).abs() < 0.01,
        "{p:?}"
    );
}
