use super::*;
use std::collections::BTreeSet;
pub(in crate::plan_trace::app) fn fixture(kind: sections::Kind, positive: bool) -> App {
    let mut app = App::new_project();
    app.building.enabled = true;
    app.editing_views.data.items = vec![editing_views::Definition {
        id: 1,
        plane: sections::Plane {
            kind: Some(kind),
            name: "Вид 1".into(),
            positive,
            offset_mm: 1500.,
            ..Default::default()
        },
        depth_mm: 3000.,
    }];
    app.underlays.push(Underlay {
        id: 17,
        name: "section.pdf".into(),
        visible: true,
        transparency: 0.,
        scale: 1.,
        scale_y: Some(1.5),
        angle_rad: 0.2,
        origin: [100., 200.],
        data: UnderlayData::Pdf {
            width: 1,
            height: 1,
            rgba: vec![255; 4],
            size_mm: [2000., 1000.],
            page: 1,
            source: None,
        },
    });
    app.sync_underlays();
    app.open_editing_view(1);
    app.property_apply(
        &[object_properties::Item::Underlay(17)],
        object_properties::Change::UnderlayView(Some(1)),
        egui::Id::unique("attach"),
    );
    app.selected_underlay = Some(17);
    app
}
#[test]
fn view_underlay_world_mapping_and_visibility_cover_all_planes_and_sides() {
    for kind in sections::Kind::ALL {
        for positive in [false, true] {
            let mut app = fixture(kind, positive);
            app.building.underlay_offsets.insert(17, 250.);
            let frame = app.underlay_view_frame(17).unwrap();
            let points = app.underlay_world_corners(17).unwrap();
            for (uv, world) in app.underlays[0].corners().unwrap().into_iter().zip(points) {
                let back = frame.coords(world);
                assert!((back[0] - uv[0]).abs() < 1e-9 && (back[1] - uv[1]).abs() < 1e-9);
                let view = &app.editing_views.data.items[0];
                assert!((view.plane.distance(0, world) - 250.).abs() < 1e-9);
            }
            assert!(!app.underlay_hidden(17));
            app.building.underlay_offsets.insert(17, 3500.);
            assert!(app.underlay_hidden(17));
            app.building.underlay_offsets.insert(17, 250.);
            app.building.hidden_floors.insert(1);
            assert!(!app.underlay_hidden(17));
            let mut other = app.editing_views.data.items[0].clone();
            other.id = 2;
            app.editing_views.data.items.push(other);
            app.open_editing_view(2);
            assert!(app.underlay_hidden(17));
            app.close_editing_view();
            app.spatial.enabled = true;
            assert!(!app.underlay_hidden(17));
            app.spatial.enabled = false;
            assert!(app.underlay_hidden(17));
        }
    }
}
#[test]
fn view_underlay_attachment_and_depth_are_undoable_and_locks_are_respected() {
    let mut app = fixture(sections::Kind::Xoz, true);
    assert_eq!(app.building.underlay_views.get(&17), Some(&1));
    app.undo();
    assert!(!app.building.underlay_views.contains_key(&17));
    app.underlays_locked = true;
    app.property_apply(
        &[object_properties::Item::Underlay(17)],
        object_properties::Change::UnderlayView(Some(1)),
        egui::Id::unique("locked"),
    );
    assert!(!app.building.underlay_views.contains_key(&17));
    app.underlays_locked = false;
    app.property_apply(
        &[object_properties::Item::Underlay(17)],
        object_properties::Change::UnderlayView(Some(1)),
        egui::Id::unique("attach-again"),
    );
    let before = app.underlay_world_corners(17).unwrap();
    app.property_apply(
        &[object_properties::Item::Underlay(17)],
        object_properties::Change::UnderlayOffset(500.),
        egui::Id::unique("depth"),
    );
    assert_ne!(before, app.underlay_world_corners(17).unwrap());
    app.undo();
    assert_eq!(before, app.underlay_world_corners(17).unwrap());
}
#[test]
fn view_underlay_roundtrip_legacy_validation_and_delete_undo_keep_attachment() {
    let mut app = fixture(sections::Kind::Yoz, false);
    let expected = app.underlay_world_corners(17).unwrap();
    let json = serde_json::to_value(app.project_snapshot()).unwrap();
    let mut restored = App::new_project();
    restored
        .apply_project(
            serde_json::from_value(json.clone()).unwrap(),
            "views.slab.zip".into(),
        )
        .unwrap();
    assert_eq!(restored.underlay_world_corners(17).unwrap(), expected);
    restored.remove_underlays(&BTreeSet::from([17]), false);
    restored.sync_building_objects();
    assert!(restored.building.underlay_views.is_empty());
    restored.undo_underlay();
    assert_eq!(restored.underlay_world_corners(17).unwrap(), expected);
    let mut invalid = json.clone();
    invalid["building"]["underlay_views"]["17"] = serde_json::json!(999);
    assert!(restored
        .apply_project(
            serde_json::from_value(invalid).unwrap(),
            "bad.slab.zip".into()
        )
        .is_err());
    let mut legacy = json;
    legacy["building"]
        .as_object_mut()
        .unwrap()
        .remove("underlay_views");
    restored
        .apply_project(
            serde_json::from_value(legacy).unwrap(),
            "legacy.slab.zip".into(),
        )
        .unwrap();
    assert!(restored.building.underlay_views.is_empty());
}
#[test]
fn view_underlay_cad_nodes_snap_in_world_space_and_hidden_layers_do_not() {
    let mut app = fixture(sections::Kind::Xoz, true);
    let drawing=crate::plan_trace::import::from_bytes(b"0\nSECTION\n2\nENTITIES\n0\nLINE\n8\nA\n10\n0\n20\n0\n11\n1000\n21\n1000\n0\nENDSEC\n0\nEOF\n","test.dxf").unwrap();
    app.underlays[0].data = UnderlayData::Dxf(drawing);
    app.sync_underlays();
    let nodes = app.underlay_view_nodes(&app.underlays[0]);
    assert!(!nodes.is_empty());
    let f = app.editing_view_frame().unwrap();
    let project = |p| {
        let uv = f.coords(p);
        (
            egui::pos2((100. + uv[0] * 0.1) as f32, (700. - uv[1] * 0.1) as f32),
            0.,
        )
    };
    let rect = Rect::from_min_max(egui::pos2(0., 0.), egui::pos2(1000., 1000.));
    let found = app
        .spatial_vertex_snap(project(nodes[0]).0, &project, &[], rect, None)
        .unwrap();
    assert_eq!(found.1, nodes[0]);
    assert!(app
        .spatial_snap_without_underlay(project(nodes[0]).0, &project, &[], rect, Some(17))
        .is_none());
    app.layers.get_mut("#17 · A").unwrap().visible = false;
    assert!(app
        .spatial_vertex_snap(project(nodes[0]).0, &project, &[], rect, None)
        .is_none());
}

#[test]
fn view_underlay_pointer_resize_keeps_plane_and_opposite_corner_and_undo() {
    let mut app = fixture(sections::Kind::Xoz, true);
    app.snap_settings.geometry_nodes = false;
    let original = app.underlays[0].transform();
    let corners = app.underlays[0].corners().unwrap();
    let opposite = corners[2];
    let target: Point = std::array::from_fn(|i| opposite[i] + (corners[0][i] - opposite[i]) * 1.5);
    let f = app.editing_view_frame().unwrap();
    let project = |p| {
        let uv = f.coords(p);
        (
            egui::pos2((100. + uv[0] * 0.1) as f32, (700. - uv[1] * 0.1) as f32),
            0.,
        )
    };
    let at = project(app.underlay_world(17, corners[0])).0;
    let to = project(app.underlay_world(17, target)).0;
    let ctx = egui::Context::default();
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
                    app.spatial_underlay_edit(ui, &response, rect, &project, &[]);
                });
            },
        );
    };
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(&mut app, vec![]);
    frame(&mut app, vec![egui::Event::PointerMoved(at)]);
    frame(&mut app, vec![button(at, true)]);
    assert!(app.underlay_drag.is_some());
    frame(&mut app, vec![egui::Event::PointerMoved(to)]);
    frame(&mut app, vec![button(to, false)]);
    assert!(app.underlay_drag.is_none());
    assert!((app.underlays[0].scale - 1.5).abs() < 1e-5);
    for (actual, expected) in app.underlays[0].corners().unwrap()[2]
        .into_iter()
        .zip(opposite)
    {
        assert!((actual - expected).abs() < 1e-5);
    }
    assert!(app
        .underlay_world_corners(17)
        .unwrap()
        .iter()
        .all(|p| (p[1] - 1500.).abs() < 1e-9));
    assert!(app.undo_underlay());
    assert_eq!(app.underlays[0].transform(), original);
}
