use super::*;
use constraints::AxisLocks;

fn project([x, y, z]: [f64; 3]) -> (Pos2, f64) {
    (
        egui::pos2(
            400. + (x * 0.1 + y * 0.04) as f32,
            600. - (z * 0.07 + y * 0.02) as f32,
        ),
        z,
    )
}
fn locks(flags: [bool; 3]) -> AxisLocks {
    let mut locks = AxisLocks::default();
    for (i, value) in flags.into_iter().enumerate() {
        assert!(locks.set(i, value));
    }
    locks
}
fn scene(flags: [bool; 3]) -> (App, [[f64; 3]; 2]) {
    let mut app = App::new_project();
    let ends = [[1000., 1000., 1500.], [1300., 1400., 2700.]];
    for [x, y, z] in ends {
        app.begin(Kind::Auxiliary);
        app.sketch_click([x, y], false);
        app.sketch_click([x + 4000., y], false);
        app.finish();
        app.cancel();
        app.contours.last_mut().unwrap().placement.slab.offset_mm = z;
    }
    app.sync_building_objects();
    app.spatial.enabled = true;
    app.measurements.active = true;
    app.measurements.locks = locks(flags);
    (app, ends)
}
fn frame(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) {
    let _ = crate::plan_trace::headless::ui(
        &ctx,
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1200., 800.))),
            events,
            ..Default::default()
        },
        |root| {
            egui::CentralPanel::default().show(root, |ui| {
                let (rect, response) =
                    ui.allocate_exact_size(ui.available_size(), egui::Sense::click());
                app.spatial_measurements(ui, &response, rect, &project, &[], &[], None, true);
            });
        },
    );
}
fn click(app: &mut App, ctx: &egui::Context, point: Pos2) {
    for pressed in [true, false] {
        frame(
            app,
            ctx,
            vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
}

#[test]
fn all_allowed_lock_combinations_create_projected_dimensions_and_keep_the_offset_in_plane() {
    for (flags, expected, normal) in [
        ([false, false, false], [1300., 1400., 2700.], None),
        ([true, false, false], [1000., 1400., 2700.], Some(0)),
        ([false, true, false], [1300., 1000., 2700.], Some(1)),
        ([false, false, true], [1300., 1400., 1500.], Some(2)),
        ([true, true, false], [1000., 1000., 2700.], Some(0)),
        ([true, false, true], [1000., 1400., 1500.], Some(2)),
        ([false, true, true], [1300., 1000., 1500.], Some(2)),
    ] {
        let (mut app, raw) = scene(flags);
        let original = app.contours.clone();
        let ctx = egui::Context::default();
        frame(&mut app, &ctx, vec![]);
        for p in raw {
            click(&mut app, &ctx, project(p).0);
        }
        assert_eq!(app.measurements.spatial_draft, raw.to_vec());
        let center = project(std::array::from_fn(|i| (raw[0][i] + expected[i]) * 0.5)).0;
        click(&mut app, &ctx, center + egui::vec2(60., -30.));
        assert_eq!(app.measurements.items.len(), 1, "flags {flags:?}");
        let m = &app.measurements.items[0];
        assert_eq!(m.xyz(), [raw[0], expected]);
        let length = (expected[0] - raw[0][0])
            .hypot(expected[1] - raw[0][1])
            .hypot(expected[2] - raw[0][2]);
        assert!((m.length() - length).abs() < 1e-8);
        let shift = m.spatial.as_ref().unwrap().shift;
        assert!(shift.iter().any(|v| v.abs() > 0.1));
        if let Some(normal) = normal {
            assert_eq!(shift[normal], 0.);
            let dot = (0..3)
                .map(|i| shift[i] * (expected[i] - raw[0][i]))
                .sum::<f64>();
            assert!(dot.abs() / length < 0.01);
        }
        let restored: Measurement =
            serde_json::from_slice(&serde_json::to_vec(m).unwrap()).unwrap();
        assert_eq!(restored.xyz(), m.xyz());
        assert!(restored
            .spatial
            .unwrap()
            .shift
            .iter()
            .zip(shift)
            .all(|(a, b)| (a - b).abs() < 1e-8));
        assert_eq!(app.contours, original);
        assert!(app.measurements.spatial_draft.is_empty());
    }
}

#[test]
fn unsnapped_second_point_is_picked_on_the_locked_plane_through_first_point() {
    for (flags, expected) in [
        ([true, false, false], [1000., 2200., 2100.]),
        ([false, true, false], [2300., 1000., 2100.]),
        ([false, false, true], [2300., 2200., 1500.]),
    ] {
        let (mut app, raw) = scene(flags);
        let ctx = egui::Context::default();
        frame(&mut app, &ctx, vec![]);
        click(&mut app, &ctx, project(raw[0]).0);
        app.snap_settings.geometry_nodes = false;
        click(&mut app, &ctx, project(expected).0);
        assert_eq!(app.measurements.spatial_draft.len(), 2);
        for i in 0..3 {
            assert!((app.measurements.spatial_draft[1][i] - expected[i]).abs() < 0.02);
        }
    }
}

#[test]
fn three_locks_are_rejected_and_valid_drafts_keep_original_coordinates_for_unlocking() {
    let mut settings = locks([true, true, false]);
    assert!(!settings.set(2, true));
    assert_eq!(settings.count(), 2);
    assert!(!settings.get(2));
    let mut tool = Tool::default();
    tool.active = true;
    tool.click([1000., 1000.]).unwrap();
    tool.click([1300., 1400.]).unwrap();
    tool.locks.set(0, true);
    assert!(tool.revalidate_draft());
    assert_eq!(
        tool.planar_endpoint(tool.first.unwrap(), tool.second.unwrap()),
        [1000., 1400.]
    );
    assert_eq!(tool.second, Some([1300., 1400.]));
    tool.locks.set(0, false);
    assert!(tool.revalidate_draft());
    assert_eq!(
        tool.planar_endpoint(tool.first.unwrap(), tool.second.unwrap()),
        [1300., 1400.]
    );
    tool.locks.set(0, true);
    tool.locks.set(1, true);
    assert!(!tool.revalidate_draft());
    assert!(tool.second.is_none());
    assert_eq!(tool.first, Some([1000., 1000.]));
}

#[test]
fn zero_length_projection_cannot_finish_second_pick_and_edge_on_plane_is_safe() {
    let (mut app, raw) = scene([true, true, false]);
    app.contours[1].placement.slab.offset_mm = raw[0][2];
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, project(raw[0]).0);
    click(&mut app, &ctx, project([raw[1][0], raw[1][1], raw[0][2]]).0);
    assert_eq!(app.measurements.spatial_draft.len(), 1);
    assert!(app.measurements.items.is_empty());
    assert!(app.status.contains("совпадают"));
    let settings = locks([false, false, true]);
    let edge_on = |p: [f64; 3]| (egui::pos2(p[1] as f32, p[2] as f32), p[0]);
    assert!(settings
        .world_on_plane([0.; 3], egui::pos2(10., 10.), &edge_on)
        .is_none());
    assert_eq!(
        settings.shift([[0.; 3], [0., 1000., 0.]], egui::pos2(20., 20.), &edge_on),
        [0.; 3]
    );
}
