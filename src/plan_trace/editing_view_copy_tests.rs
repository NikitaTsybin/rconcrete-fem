use super::*;
fn fixture() -> App {
    let mut app = App::new_project();
    app.building.enabled = true;
    app.building.floors.push(building::Floor {
        id: 2,
        name: "Этаж 2".into(),
        elevation_mm: 3000.,
        height_mm: 3000.,
    });
    let column = |id, y| {
        serde_json::from_value::<Contour>(serde_json::json!({"id":id,"kind":"Column","points":[[1000.,y]],"parent":null,"support_open":false,"load":null,"refinement":null,"curves":[]})).unwrap()
    };
    app.contours = vec![column(1, 1200.), column(2, 2500.)];
    app.next_id = 3;
    app.building.contour_floors = BTreeMap::from([(1, 1), (2, 2)]);
    app.sync_building_objects();
    app.sync_stiffness_sources();
    app.editing_views.data.items = vec![editing_views::Definition {
        id: 1,
        plane: sections::Plane {
            name: "XZ".into(),
            kind: Some(sections::Kind::Xoz),
            positive: true,
            ..Default::default()
        },
        depth_mm: 5000.,
    }];
    app.open_editing_view(1);
    app.select_ids([1, 2], egui::Modifiers::NONE);
    app
}
#[test]
fn editing_view_copy_keeps_each_elements_depth_height_and_floor_without_duplicates() {
    let mut app = fixture();
    let original = app.contours.clone();
    let bundle = app.copy_bundle().unwrap();
    let bundle = Bundle::read(&bundle.text().unwrap()).unwrap().unwrap();
    let base = bundle.base;
    let delta = [500., 0., 250.];
    app.clipboard_op = Some(Operation::Place(Pending {
        bundle: bundle.clone(),
        repeat: true,
        parent: None,
    }));
    app.editing_views.copy_delta = Some(delta);
    app.commit_paste([base[0] + 500., base[1]]).unwrap();
    assert_eq!(app.contours.len(), 4);
    for (i, c) in app.contours[2..].iter().enumerate() {
        assert_eq!(c.points[0], [1500., original[i].points[0][1]]);
        assert_eq!(app.building.owner(c.id), (i + 1) as u64);
        assert_eq!(
            app.source_heights(c),
            vec![(i as f64) * 3000. + 250., (i as f64 + 1.) * 3000. + 250.]
        );
    }
    app.editing_views.copy_delta = Some(delta);
    app.commit_paste([base[0] + 500., base[1]]).unwrap();
    assert_eq!(app.contours.len(), 4);
    assert_eq!(app.history.len(), 1);
    app.cancel(); // Finish repeated placement before undoing the committed copy.
    app.undo();
    assert_eq!(app.contours, original);
}
#[test]
fn editing_view_xy_copy_preserves_absolute_z_for_elements_on_different_floors() {
    let mut app = fixture();
    app.close_editing_view();
    app.editing_views.data.items[0].plane.kind = Some(sections::Kind::Xoy);
    app.editing_views.data.items[0].plane.offset_mm = 6000.;
    app.editing_views.data.items[0].plane.positive = false;
    app.editing_views.data.items[0].depth_mm = 10000.;
    app.open_editing_view(1);
    app.select_ids([1, 2], egui::Modifiers::NONE);
    let bundle = app.copy_bundle().unwrap();
    let target = [bundle.base[0] + 500., bundle.base[1] + 200.];
    app.editing_views.copy_delta = Some([500., 200., 0.]);
    let plan = app
        .prepare_paste(&bundle, None, target, 1, app.next_id)
        .unwrap();
    app.apply_paste_plan(plan, &bundle);
    assert_eq!(app.source_heights(&app.contours[2]), vec![0., 3000.]);
    assert_eq!(app.source_heights(&app.contours[3]), vec![3000., 6000.]);
}
