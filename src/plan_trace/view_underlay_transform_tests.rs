use super::*;
#[test]
fn view_underlay_move_rotate_scale_use_uv_and_undo_preserves_plane_for_both_sides() {
    for positive in [true, false] {
        let mut app = view_underlays::tests::fixture(sections::Kind::Xoz, positive);
        let before = app.underlays[0].transform();
        let original_world = app.underlay_world_corners(17).unwrap();
        app.begin_scaling(Mode::Move);
        app.scaling_op.as_mut().unwrap().center = Some([0., 0.]);
        app.commit_move([400., 600.]).unwrap();
        assert_eq!(
            app.underlays[0].origin,
            [before.origin[0] + 400., before.origin[1] + 600.]
        );
        assert_eq!(app.building.underlay_offsets.get(&17), Some(&0.));
        app.undo();
        assert_eq!(app.underlays[0].transform(), before);
        app.select_underlay(17);
        app.begin_scaling(Mode::Rotate);
        let op = app
            .scaling_op
            .as_mut()
            .expect("rotation available for attached underlay");
        op.center = Some(before.origin);
        op.factor = std::f64::consts::FRAC_PI_2;
        app.commit_transform(1., [0., 0.]).unwrap();
        assert!(
            (app.underlays[0].angle_rad - before.angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12
        );
        app.undo();
        assert_eq!(app.underlays[0].transform(), before);
        app.select_underlay(17);
        app.begin_scaling(Mode::Factor);
        app.scaling_op
            .as_mut()
            .expect("scale available for attached underlay")
            .center = Some(before.origin);
        app.commit_scaling(2.).unwrap();
        assert_eq!(
            app.underlays[0].transform().scale,
            before.scale.map(|s| s * 2.)
        );
        let view = &app.editing_views.data.items[0];
        assert!(app.underlay_world_corners(17).unwrap().iter().all(|p| view
            .plane
            .distance(0, *p)
            .abs()
            < 1e-9));
        app.undo();
        assert_eq!(app.underlay_world_corners(17).unwrap(), original_world);
    }
}
