use super::*;
use crate::plan_trace::fem::element::Material;
fn fixture() -> App {
    let mut app = App::new_project();
    app.building.enabled = true;
    app.spatial.enabled = true;
    let c = |id, kind: &str, points: Vec<Point>, parent| {
        serde_json::from_value::<Contour>(serde_json::json!({"id":id,"kind":kind,"points":points,"parent":parent,"support_open":kind=="Support","load":null,"refinement":null,"curves":[]})).unwrap()
    };
    app.contours = vec![
        c(
            1,
            "Slab",
            vec![
                [-1000., -1000.],
                [5000., -1000.],
                [5000., 3000.],
                [-1000., 3000.],
            ],
            None,
        ),
        c(2, "Support", vec![[0., 0.], [4000., 0.]], None),
        c(3, "Column", vec![[2500., 1000.]], None),
        c(4, "WallOpening", vec![[1000., 0.], [2000., 0.]], Some(2)),
    ];
    app.contours[3].placement.wall_opening_bottom_mm = 500.;
    app.contours[3].placement.wall_opening_height_mm = 1000.;
    app.next_id = 5;
    app.sync_building_objects();
    app.sync_stiffness_sources();
    app
}
#[test]
fn visibility_master_wall_switch_hides_surfaces_openings_and_refreshes_cached_draw_list() {
    let mut app = fixture();
    let original = app.contours.clone();
    let scene = crate::plan_trace::fem::shell::Scene {
        xyz: vec![
            [0., 0., 0.],
            [4000., 0., 0.],
            [4000., 0., 3000.],
            [0., 0., 3000.],
            [0., 3000., 0.],
        ],
        surfaces: vec![
            crate::plan_trace::fem::shell::Surface {
                rigid_z_mm: 0.,
                nodes: vec![0, 1, 2, 3],
                material: Material::default(),
                display: vec![],
                support: Some(2),
            },
            crate::plan_trace::fem::shell::Surface {
                rigid_z_mm: 0.,
                nodes: vec![0, 1, 4],
                material: Material::default(),
                display: vec![],
                support: None,
            },
        ],
        ..Default::default()
    };
    let before = app.spatial_draw_list(&scene);
    assert_eq!(before.surfaces, vec![0, 1]);
    app.drawing_visibility.contours[2] = false;
    let hidden = app.spatial_draw_list(&scene);
    assert_eq!(hidden.surfaces, vec![1]);
    assert!(!std::sync::Arc::ptr_eq(&before, &hidden));
    assert!(!app.selectable(&app.contours[1]));
    assert!(!app.selectable(&app.contours[3]));
    app.drawing_visibility.contours[2] = true;
    assert_eq!(app.spatial_draw_list(&scene).surfaces, vec![0, 1]);
    assert_eq!(app.contours, original);
}
#[test]
fn visibility_master_column_switch_hides_physical_extents_but_keeps_rigid_zone_and_its_snaps() {
    let mut app = fixture();
    app.support_height.rigid_columns = true;
    app.drawing_visibility.support_extents = true;
    let groups = app.column_spiders();
    assert!(!groups.is_empty());
    let mut vertices = vec![];
    app.column_world([0.; 3], 6000., &BTreeMap::new(), &mut vertices);
    assert!(!vertices.is_empty());
    app.drawing_visibility.columns = false;
    assert!(
        app.contour_visible(&app.contours[2]),
        "independent rigid zone stays visible"
    );
    vertices.clear();
    app.column_world([0.; 3], 6000., &BTreeMap::new(), &mut vertices);
    assert!(vertices.is_empty());
    let outlines = app.column_rigid_outlines();
    let (_, z, outline) = outlines.iter().find(|g| g.0 == 3).unwrap();
    let p = outline[0];
    let project = |[x, y, z]: [f64; 3]| {
        (
            egui::pos2((x * 0.1) as f32, (500. + y * 0.05 - z * 0.1) as f32),
            z - y,
        )
    };
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(1000., 800.));
    assert!(app
        .spatial_vertex_snap(project([p[0], p[1], *z]).0, &project, &[], rect, None)
        .is_some());
    assert!(
        app.spatial_vertex_snap(project([2500., 1000., *z]).0, &project, &[], rect, None)
            .is_some(),
        "visible rigid master remains snappable"
    );
    assert!(
        app.spatial_vertex_snap(project([p[0], p[1], 3000.]).0, &project, &[], rect, None)
            .is_none(),
        "hidden physical upper corner must not snap"
    );
    app.drawing_visibility.rigid_bodies = false;
    assert!(!app.selectable(&app.contours[2]));
}
