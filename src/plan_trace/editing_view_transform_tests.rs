use super::*;
fn fixture() -> App {
    let mut app = App::new_project();
    app.building.enabled = true;
    let make = |id, kind: &str, points: Vec<Point>, parent| {
        serde_json::from_value::<Contour>(serde_json::json!({"id":id,"kind":kind,"points":points,"parent":parent,"support_open":kind=="Support","load":null,"refinement":null,"curves":[]})).unwrap()
    };
    let column = make(1, "Column", vec![[1000., 1200.]], None);
    let wall = make(2, "Support", vec![[0., 1200.], [3000., 1200.]], None);
    let mut opening = make(
        3,
        "WallOpening",
        vec![[500., 1200.], [1500., 1200.]],
        Some(2),
    );
    opening.placement.wall_opening_bottom_mm = 500.;
    opening.placement.wall_opening_height_mm = 1000.;
    app.contours = vec![column, wall, opening];
    app.next_id = 4;
    app.sync_building_objects();
    app.sync_stiffness_sources();
    app.editing_views.data.items = vec![editing_views::Definition {
        id: 1,
        plane: sections::Plane {
            name: "XZ".into(),
            kind: Some(sections::Kind::Xoz),
            offset_mm: 1000.,
            positive: true,
            ..Default::default()
        },
        depth_mm: 3000.,
    }];
    app.open_editing_view(1);
    app.select_ids([1, 2], egui::Modifiers::NONE);
    app.history.clear();
    app
}
#[test]
fn editing_view_group_move_preserves_depth_children_levels_and_one_undo() {
    let mut app = fixture();
    let original = app.contours.clone();
    let levels: Vec<_> = original.iter().map(|c| app.source_heights(c)).collect();
    app.begin_scaling(Mode::Move);
    app.scaling_op.as_mut().unwrap().center = Some([0., 0.]);
    app.commit_move([1000., 500.]).unwrap();
    for (i, c) in app.contours.iter().enumerate() {
        for (p, q) in c.points.iter().zip(&original[i].points) {
            assert_eq!(p[0], q[0] + 1000.);
            assert_eq!(p[1], q[1]);
        }
        for (z, old) in app.source_heights(c).iter().zip(&levels[i]) {
            assert_eq!(*z, *old + 500.);
        }
    }
    assert_eq!(app.contours[2].placement.wall_opening_bottom_mm, 500.);
    assert_eq!(app.history.len(), 1);
    app.undo();
    assert_eq!(app.contours, original);
}
#[test]
fn editing_view_move_updates_underlay_and_dimensions_and_restores_their_z() {
    let mut app = fixture();
    app.select_only(Some(1));
    app.underlays.push(Underlay {
        id: 1,
        name: "test.pdf".into(),
        visible: true,
        transparency: 0.3,
        origin: [100., 1200.],
        scale: 1.,
        scale_y: None,
        angle_rad: 0.,
        data: UnderlayData::Pdf {
            width: 1,
            height: 1,
            rgba: vec![255; 4],
            size_mm: [210., 297.],
            page: 1,
            source: None,
        },
    });
    app.sync_underlays();
    app.selected_underlay = Some(1);
    app.measurements.items = vec![measurements::Measurement {
        id: 1,
        a: [0., 1200.],
        b: [1000., 1200.],
        offset: Some(200.),
        spatial: None,
    }];
    app.measurements.selected.insert(1);
    let old_z = app.underlay_z(1);
    let old_offset = app.building.underlay_offsets.get(&1).copied();
    app.begin_scaling(Mode::Move);
    app.scaling_op.as_mut().unwrap().center = Some([0., 0.]);
    app.commit_move([1000., 500.]).unwrap();
    assert_eq!(app.underlays[0].origin, [1100., 1200.]);
    assert_eq!(app.underlay_z(1), old_z + 500.);
    assert_eq!(
        app.measurements.items[0].xyz(),
        [[1000., 1200., 500.], [2000., 1200., 500.]]
    );
    app.undo();
    assert_eq!(app.underlays[0].origin, [100., 1200.]);
    assert_eq!(app.building.underlay_offsets.get(&1).copied(), old_offset);
    assert!(app.measurements.items[0].spatial.is_none());
}
#[test]
fn editing_view_vertical_unsupported_rotation_and_locked_objects_leave_model_unchanged() {
    let mut app = fixture();
    let before = app.contours.clone();
    app.begin_scaling(Mode::Rotate);
    assert!(app.scaling_op.is_none());
    assert_eq!(app.contours, before);
    app.begin_scaling(Mode::Factor);
    assert!(app.scaling_op.is_none());
    app.contours[2].placement.movement_locked = true;
    app.begin_scaling(Mode::Move);
    assert!(app.scaling_op.is_none());
    assert_eq!(app.history.len(), 0);
}
