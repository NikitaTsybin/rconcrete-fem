use super::*;
fn line(id: u64, points: Vec<Point>) -> Contour {
    serde_json::from_value(serde_json::json!({"id":id,"kind":"Auxiliary","points":points,"curves":[],"parent":null,"support_open":true,"load":null,"refinement":null})).unwrap()
}
fn fixture() -> App {
    let mut app = App::default();
    app.contours = vec![
        line(1, vec![[0., 0.], [1000., 0.]]),
        line(2, vec![[1500., 500.], [1500., 1500.]]),
    ];
    app.next_id = 3;
    app.rebuild_index();
    app
}
fn hit(id: u64, point: Point) -> Hit {
    Hit {
        id,
        segment: 0,
        point,
        z: 0.,
    }
}

fn corner_hit(id: u64, segment: usize) -> Hit {
    Hit {
        segment,
        ..hit(id, [0., 0.])
    }
}
fn square() -> Contour {
    let mut c = line(1, vec![[0., 0.], [1000., 0.], [1000., 1000.], [0., 1000.]]);
    c.kind = Kind::Slab;
    c
}

fn sides_of_arc(c: &Contour) -> (usize, usize) {
    let curves = geometry_ops::path(c);
    let a = curves
        .iter()
        .position(|c| matches!(c, Curve::Arc(_)))
        .unwrap();
    (
        (a + curves.len() - 1) % curves.len(),
        (a + 1) % curves.len(),
    )
}
#[test]
fn zero_and_changed_radius_replace_existing_slab_arc_across_all_corners_and_windings() {
    for reverse in [false, true] {
        let mut c = square();
        if reverse {
            c.points.reverse();
        }
        for i in 0..4 {
            let rounded = geometry_ops::fillet_corner(&c, i, (i + 1) % 4, 200.).unwrap();
            let (a, b) = sides_of_arc(&rounded);
            for swap in [false, true] {
                let (a, b) = if swap { (b, a) } else { (a, b) };
                let sharp = geometry_ops::fillet_corner(&rounded, a, b, 0.).unwrap();
                assert!(sharp.closed());
                assert_eq!(sharp.curves.len(), 4);
                assert!(sharp.curves.iter().all(|s| matches!(s, Curve::Line(..))));
                assert_eq!(sharp.points.len(), 4);
                for p in &c.points {
                    assert!(sharp
                        .points
                        .iter()
                        .any(|q| (p[0] - q[0]).hypot(p[1] - q[1]) < 1e-7));
                }
                model::validate_candidate(&[sharp.clone()], &sharp).unwrap();
                for r in [100., 350.] {
                    let resized = geometry_ops::fillet_corner(&rounded, a, b, r).unwrap();
                    let dims: Vec<_> = resized
                        .curves
                        .iter()
                        .filter_map(Curve::arc_dimensions)
                        .collect();
                    assert_eq!(dims.len(), 1);
                    assert!((dims[0].radius - r).abs() < 1e-6);
                    model::validate_candidate(&[resized.clone()], &resized).unwrap();
                }
            }
        }
    }
}
#[test]
fn zero_fillet_restores_open_l_wall_keeps_other_arcs_and_is_noop_on_sharp_corner() {
    let c = line(1, vec![[0., -1000.], [0., 0.], [1000., 0.]]);
    let rounded = geometry_ops::fillet_corner(&c, 0, 1, 200.).unwrap();
    let sharp = geometry_ops::fillet_corner(&rounded, 0, 2, 0.).unwrap();
    assert_eq!(sharp.points, c.points);
    assert_eq!(sharp.curves.len(), 2);
    let mut app = fixture();
    app.contours = vec![c.clone()];
    app.next_id = 2;
    app.rebuild_index();
    app.cad_edit.radius = 0.;
    let depth = app.history.len();
    app.cad_apply_fillet(corner_hit(1, 0), corner_hit(1, 1))
        .unwrap();
    assert_eq!(app.contours, vec![c]);
    assert_eq!(app.history.len(), depth);
    assert!(app.status.contains("уже"));
    let rounded = geometry_ops::fillet_corner(&square(), 0, 1, 200.).unwrap();
    let twice = geometry_ops::fillet_corner(&rounded, 2, 3, 120.).unwrap();
    let other = twice
        .curves
        .iter()
        .filter(|c| matches!(c, Curve::Arc(_)))
        .nth(1)
        .unwrap()
        .clone();
    let sharp = geometry_ops::fillet_corner(&twice, 0, 2, 0.).unwrap();
    let arcs: Vec<_> = sharp
        .curves
        .iter()
        .filter(|c| matches!(c, Curve::Arc(_)))
        .collect();
    assert_eq!(arcs, vec![&other]);
    // A line between selected sides is meaningful geometry, not an old fillet.
    assert!(geometry_ops::fillet_corner(&square(), 0, 2, 0.).is_err());
}
#[test]
fn zero_fillet_updates_linked_walls_as_one_undo_and_rejects_remote_lock() {
    let mut app = fixture();
    let mut c = line(1, vec![[0., 0.], [1000., 0.], [1000., 1000.]]);
    c.kind = Kind::Support;
    app.contours = vec![geometry_ops::fillet_corner(&c, 0, 1, 200.).unwrap()];
    app.next_id = 2;
    app.building.enabled = true;
    app.building.floors.push(building::Floor {
        id: 2,
        name: "Этаж 2".into(),
        elevation_mm: 3000.,
        height_mm: 3000.,
    });
    app.sync_building_objects();
    app.replicate_contours_to_floors(&[1], &std::collections::BTreeSet::from([1, 2]))
        .unwrap();
    let before = app.contours.clone();
    let depth = app.history.len();
    app.cad_edit.radius = 0.;
    app.cad_apply_fillet(corner_hit(1, 0), corner_hit(1, 2))
        .unwrap();
    assert_eq!(app.contours.len(), 2);
    assert_eq!(app.contours[0].points, c.points);
    assert_eq!(app.contours[0].curves, app.contours[1].curves);
    assert_eq!(app.history.len(), depth + 1);
    app.undo();
    assert_eq!(app.contours, before);
    app.contours[1].placement.movement_locked = true;
    app.sync_building_objects();
    let before = app.contours.clone();
    assert!(app
        .cad_apply_fillet(corner_hit(1, 0), corner_hit(1, 2))
        .is_err());
    assert_eq!(app.contours, before);
    assert_eq!(app.history.len(), depth);
}
#[test]
fn slab_corner_fillet_covers_every_corner_winding_and_click_order_with_true_quarter_arc() {
    use mini_fem::geo::Area;
    for reverse in [false, true] {
        let mut c = square();
        if reverse {
            c.points.reverse();
        }
        for i in 0..4 {
            for swap in [false, true] {
                let j = (i + 1) % 4;
                let (a, b) = if swap { (j, i) } else { (i, j) };
                let rounded = geometry_ops::fillet_corner(&c, a, b, 200.).unwrap();
                assert!(rounded.closed());
                assert_eq!(rounded.id, c.id);
                assert_eq!(rounded.curves.len(), 5);
                model::validate_candidate(&[rounded.clone()], &rounded).unwrap();
                let arc = rounded
                    .curves
                    .iter()
                    .find_map(Curve::arc_dimensions)
                    .unwrap();
                assert!((arc.radius - 200.).abs() < 1e-7);
                let pairs = rounded
                    .curves
                    .windows(2)
                    .map(|w| (w[0].endpoints().1, w[1].endpoints().0))
                    .chain(std::iter::once((
                        rounded.curves.last().unwrap().endpoints().1,
                        rounded.curves[0].endpoints().0,
                    )));
                assert!(pairs
                    .into_iter()
                    .all(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-7));
                let p = &rounded.points;
                let area =
                    mini_fem::geo::Polygon::new(mini_fem::geo::LineString::from(p.clone()), vec![]);
                let expected = 1e6 - (1. - std::f64::consts::PI / 4.) * 200_f64.powi(2);
                // The display cache has a 1 mm chord tolerance; the analytic radius above is exact.
                let cache_area_bound = 1. * std::f64::consts::FRAC_PI_2 * 200.;
                assert!((area.unsigned_area() - expected).abs() < cache_area_bound);
                assert_eq!(area.signed_area().is_sign_positive(), !reverse);
            }
        }
    }
    let c = geometry_ops::fillet_corner(&square(), 0, 1, 200.).unwrap();
    let Curve::Arc(p) = &c.curves[1] else {
        panic!("analytic arc expected")
    };
    assert!((p[0][0] - 800.).abs() < 1e-7 && p[0][1].abs() < 1e-7);
    assert!((p[2][1] - 200.).abs() < 1e-7 && (p[2][0] - 1000.).abs() < 1e-7);
}
#[test]
fn single_wall_internal_corner_preserves_id_properties_and_other_arcs_with_one_undo() {
    let mut app = fixture();
    app.contours = vec![line(
        1,
        vec![
            [0., 0.],
            [1000., 0.],
            [1000., 1000.],
            [2000., 1000.],
            [2000., 2000.],
        ],
    )];
    app.contours[0].kind = Kind::Support;
    app.contours[0].mesh_size_mm = 200.;
    app.contours[0].name = "Г-образная стена".into();
    app.next_id = 2;
    app.rebuild_index();
    let before = app.contours.clone();
    let depth = app.history.len();
    app.cad_edit.radius = 200.;
    app.cad_apply_fillet(corner_hit(1, 1), corner_hit(1, 2))
        .unwrap();
    assert_eq!(app.contours.len(), 1);
    assert_eq!(app.history.len(), depth + 1);
    let c = &app.contours[0];
    assert_eq!(c.id, 1);
    assert_eq!(c.mesh_size_mm, 200.);
    assert_eq!(c.name, before[0].name);
    assert_eq!(c.points.first(), before[0].points.first());
    assert_eq!(c.points.last(), before[0].points.last());
    assert_eq!(
        c.curves
            .iter()
            .filter(|c| matches!(c, Curve::Arc(_)))
            .count(),
        1
    );
    // The next corner is between two lines; the existing arc must remain analytic.
    app.cad_apply_fillet(corner_hit(1, 3), corner_hit(1, 4))
        .unwrap();
    assert_eq!(
        app.contours[0]
            .curves
            .iter()
            .filter(|c| matches!(c, Curve::Arc(_)))
            .count(),
        2
    );
    app.undo();
    app.undo();
    assert_eq!(app.contours, before);
}
#[test]
fn corner_fillet_rejects_bad_radius_nonadjacent_sides_and_cut_out_opening_atomically() {
    let c = square();
    for (a, b, r) in [
        (0, 0, 200.),
        (0, 2, 200.),
        (0, 1, -1.),
        (0, 1, 1000.),
        (0, 1, f64::NAN),
    ] {
        assert!(geometry_ops::fillet_corner(&c, a, b, r).is_err());
    }
    let mut app = fixture();
    app.contours = vec![c];
    app.next_id = 2;
    app.rebuild_index();
    let mut hole = square();
    hole.id = 2;
    hole.kind = Kind::Hole;
    hole.parent = Some(1);
    hole.points = vec![[940., 10.], [990., 10.], [990., 60.], [940., 60.]];
    app.contours.push(hole);
    app.next_id = 3;
    app.rebuild_index();
    let before = app.contours.clone();
    let depth = app.history.len();
    app.cad_edit.radius = 200.;
    assert!(app
        .cad_apply_fillet(corner_hit(1, 0), corner_hit(1, 1))
        .is_err());
    assert_eq!(app.contours, before);
    assert_eq!(app.history.len(), depth);
    let mut beam = line(1, vec![[0., 0.], [1000., 0.], [1000., 1000.]]);
    beam.kind = Kind::Beam;
    beam.placement.beam_z_mm = Some(vec![0., 1000., 2000.]);
    assert!(geometry_ops::fillet_corner(&beam, 0, 1, 200.).is_err());
}
#[test]
fn corner_fillet_propagates_to_linked_floors_and_remote_lock_prevents_partial_changes() {
    let mut app = fixture();
    app.contours = vec![square()];
    app.next_id = 2;
    app.building.enabled = true;
    app.building.floors.push(building::Floor {
        id: 2,
        name: "Этаж 2".into(),
        elevation_mm: 3000.,
        height_mm: 3000.,
    });
    app.sync_building_objects();
    app.replicate_contours_to_floors(&[1], &std::collections::BTreeSet::from([1, 2]))
        .unwrap();
    let before = app.contours.clone();
    let depth = app.history.len();
    app.cad_edit.radius = 200.;
    app.cad_apply_fillet(corner_hit(1, 0), corner_hit(1, 1))
        .unwrap();
    assert_eq!(app.contours.len(), 2);
    assert_eq!(app.contours[0].curves, app.contours[1].curves);
    assert_eq!(
        app.contours[0].placement.floor_group,
        app.contours[1].placement.floor_group
    );
    assert_eq!(app.history.len(), depth + 1);
    app.undo();
    assert_eq!(app.contours, before);
    app.contours[1].placement.movement_locked = true;
    app.sync_building_objects();
    let locked = app.contours.clone();
    assert!(app
        .cad_apply_fillet(corner_hit(1, 0), corner_hit(1, 1))
        .is_err());
    assert_eq!(app.contours, locked);
    assert_eq!(app.history.len(), depth);
}

#[test]
fn real_canvas_rounds_slab_and_single_wall_from_two_side_clicks_without_dragging() {
    for kind in [Kind::Slab, Kind::Support] {
        let mut app = fixture();
        app.contours = vec![square()];
        app.contours[0].kind = kind;
        if kind == Kind::Support {
            app.contours[0].points.pop();
        }
        app.next_id = 2;
        app.rebuild_index();
        app.fit = false;
        app.camera.center = [500., 500.];
        app.camera.zoom = 0.35;
        app.cad_edit.radius = 200.;
        let ctx = egui::Context::default();
        let rect = frame(&mut app, &ctx, vec![]);
        frame(&mut app, &ctx, vec![]);
        let before = app.contours.clone();
        let depth = app.history.len();
        app.cad_begin(Tool::Fillet);
        let a = app.camera.screen([500., 0.], rect);
        let b = app.camera.screen([1000., 500.], rect);
        click(&mut app, &ctx, a);
        assert_eq!(
            app.cad_edit
                .operation
                .as_ref()
                .unwrap()
                .first
                .unwrap()
                .segment,
            0
        );
        frame(&mut app, &ctx, vec![egui::Event::PointerMoved(b)]);
        assert_eq!(app.contours, before);
        assert_eq!(app.history.len(), depth);
        assert!(app.drag.is_none());
        click(&mut app, &ctx, b);
        assert!(app.cad_edit.operation.is_none(), "{}", app.status);
        assert_eq!(app.contours.len(), 1);
        assert_eq!(app.history.len(), depth + 1);
        assert!(app.drag.is_none());
        assert_eq!(
            app.contours[0]
                .curves
                .iter()
                .filter(|c| matches!(c, Curve::Arc(_)))
                .count(),
            1
        );
        let rounded = app.contours.clone();
        app.cad_edit.radius = 0.;
        app.cad_begin(Tool::Fillet);
        click(&mut app, &ctx, a);
        frame(&mut app, &ctx, vec![egui::Event::PointerMoved(b)]);
        assert_eq!(app.contours, rounded);
        click(&mut app, &ctx, b);
        assert!(app.cad_edit.operation.is_none(), "{}", app.status);
        assert_eq!(app.contours[0].points, before[0].points);
        assert!(app.contours[0]
            .curves
            .iter()
            .all(|c| matches!(c, Curve::Line(..))));
        assert_eq!(app.history.len(), depth + 2);
        app.undo();
        assert_eq!(app.contours, rounded);
        app.undo();
        assert_eq!(app.contours, before);
    }
}

#[test]
fn spatial_corner_pick_rounds_closed_slab_at_its_floor_level() {
    let mut app = fixture();
    app.contours = vec![square()];
    app.next_id = 2;
    app.building.enabled = true;
    app.building.floors[0].elevation_mm = 3000.;
    app.sync_building_objects();
    app.spatial.enabled = true;
    app.cad_edit.radius = 200.;
    app.cad_begin(Tool::Fillet);
    let before = app.contours.clone();
    let ctx = egui::Context::default();
    let project = |p: [f64; 3]| {
        (
            Pos2::new(
                (100. + p[0] * 0.3 + p[2] * 0.02) as f32,
                (500. - p[1] * 0.3 + p[2] * 0.01) as f32,
            ),
            p[2],
        )
    };
    let mut run = |events: Vec<egui::Event>| {
        let _ = crate::plan_trace::headless::ui(
            &ctx,
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800., 600.))),
                events,
                ..Default::default()
            },
            |root| {
                egui::CentralPanel::default().show(root, |ui| {
                    let (rect, response) =
                        ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
                    app.cad_canvas(
                        ui,
                        &response,
                        rect,
                        response.hover_pos(),
                        &project,
                        &|_, _| None,
                        None,
                    );
                });
            },
        );
    };
    run(vec![]);
    run(vec![]);
    for p in [[500., 0., 3000.], [1000., 500., 3000.]] {
        let at = project(p).0;
        for pressed in [true, false] {
            run(vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        }
    }
    assert!(app.cad_edit.operation.is_none(), "{}", app.status);
    assert_eq!(app.source_heights(&app.contours[0]), vec![3000.]);
    assert_eq!(
        app.contours[0]
            .curves
            .iter()
            .filter(|c| matches!(c, Curve::Arc(_)))
            .count(),
        1
    );
    app.undo();
    assert_eq!(app.contours, before);
}

#[test]
fn rounded_slab_and_l_wall_project_preserves_analytic_arcs_after_save_load() {
    let mut app = App::new_project();
    let mut slab = square();
    slab.points = vec![[0., 0.], [4000., 0.], [4000., 3000.], [0., 3000.]];
    let mut wall = line(2, vec![[5500., 0.], [8500., 0.], [8500., 3000.]]);
    wall.kind = Kind::Support;
    app.contours = vec![slab, wall];
    app.next_id = 3;
    app.sync_building_objects();
    app.rebuild_index();
    app.cad_edit.radius = 600.;
    app.cad_apply_fillet(corner_hit(1, 0), corner_hit(1, 1))
        .unwrap();
    app.cad_apply_fillet(corner_hit(2, 0), corner_hit(2, 1))
        .unwrap();
    let output = std::env::var_os("FEM_FILLET_CORNER_PROJECT").map(std::path::PathBuf::from);
    let path = output.clone().unwrap_or_else(|| {
        std::env::temp_dir().join(format!(
            "fem-fillet-{}-{}.slab.zip",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    });
    app.write_soil_project(&path).unwrap();
    let mut loaded = App::new_project();
    let result = loaded.load_project_path(path.clone());
    if output.is_none() {
        std::fs::remove_file(&path).unwrap();
    }
    result.unwrap();
    assert_eq!(loaded.contours.len(), 2);
    for (c, d) in app.contours.iter().zip(&loaded.contours) {
        assert_eq!(c.id, d.id);
        assert_eq!(c.kind, d.kind);
        assert_eq!(c.closed(), d.closed());
        let arcs: Vec<_> = d.curves.iter().filter_map(Curve::arc_dimensions).collect();
        assert_eq!(arcs.len(), 1);
        assert!((arcs[0].radius - 600.).abs() < 1e-6);
        assert_eq!(c.points.len(), d.points.len());
        assert!(c
            .points
            .iter()
            .zip(&d.points)
            .all(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-8));
    }
}
#[test]
fn zero_and_round_fillet_extend_trim_and_keep_true_arc_with_one_undo() {
    for radius in [0., 200.] {
        let mut app = fixture();
        let before = app.contours.clone();
        let depth = app.history.len();
        app.cad_edit.radius = radius;
        app.cad_apply_fillet(hit(1, [500., 0.]), hit(2, [1500., 1000.]))
            .unwrap();
        assert_eq!(app.contours.len(), 1);
        assert_eq!(app.contours[0].id, 1);
        assert_eq!(app.history.len(), depth + 1);
        if radius == 0. {
            assert_eq!(
                app.contours[0].points,
                vec![[0., 0.], [1500., 0.], [1500., 1500.]]
            );
        } else {
            let arcs = app.contours[0]
                .curves
                .iter()
                .filter_map(Curve::arc_dimensions)
                .collect::<Vec<_>>();
            assert_eq!(arcs.len(), 1);
            assert!((arcs[0].radius - 200.).abs() < 1e-7);
        }
        app.undo();
        assert_eq!(app.contours, before);
    }
}
#[test]
fn fillet_keeps_clicked_sides_and_rejects_bad_radius_parallel_and_mismatched_properties() {
    let a = line(1, vec![[-1000., 0.], [1000., 0.]]);
    let b = line(2, vec![[0., -1000.], [0., 1000.]]);
    let (a, b, prepend) = geometry_ops::fillet(&a, 0, [500., 0.], &b, 0, [0., 500.], 0.).unwrap();
    let joined = contour_merge::joined_path(&a, &b, prepend).unwrap();
    assert!(joined.points.contains(&[1000., 0.]));
    assert!(joined.points.contains(&[0., 1000.]));
    assert!(!joined.points.contains(&[-1000., 0.]));
    let mut app = fixture();
    let before = app.contours.clone();
    app.cad_edit.radius = 2000.;
    assert!(app
        .cad_apply_fillet(hit(1, [500., 0.]), hit(2, [1500., 1000.]))
        .is_err());
    assert_eq!(app.contours, before);
    assert!(app.history.is_empty());
    app.cad_edit.radius = 0.;
    app.contours[1].mesh_size_mm = 500.;
    let before = app.contours.clone();
    assert!(app
        .cad_apply_fillet(hit(1, [500., 0.]), hit(2, [1500., 1000.]))
        .is_err());
    assert_eq!(app.contours, before);
    assert!(geometry_ops::fillet(
        &line(1, vec![[0., 0.], [1000., 0.]]),
        0,
        [500., 0.],
        &line(2, vec![[0., 100.], [1000., 100.]]),
        0,
        [500., 100.],
        0.
    )
    .is_err());
}
#[test]
fn offset_keeps_parallel_distances_corners_and_analytic_radius() {
    let c = line(1, vec![[0., 0.], [1000., 0.], [1000., 1000.]]);
    let out = geometry_ops::offset(&c, 100.).unwrap();
    assert_eq!(out.points, vec![[0., 100.], [900., 100.], [900., 1000.]]);
    let mut polygon = line(1, vec![[0., 0.], [1000., 0.], [1000., 1000.], [0., 1000.]]);
    polygon.support_open = false;
    let out = geometry_ops::offset(&polygon, 100.).unwrap();
    assert!((super::super::geometry::area(&out.points).abs() - 640000.).abs() < 1e-6);
    assert!(geometry_ops::offset(&polygon, 600.).is_err());
    let (a, b, prepend) = geometry_ops::fillet(
        &line(1, vec![[0., 0.], [1000., 0.]]),
        0,
        [500., 0.],
        &line(2, vec![[1000., 0.], [1000., 1000.]]),
        0,
        [1000., 500.],
        200.,
    )
    .unwrap();
    let joined = contour_merge::joined_path(&a, &b, prepend).unwrap();
    let out = geometry_ops::offset(&joined, 100.).unwrap();
    let arcs = out
        .curves
        .iter()
        .filter_map(Curve::arc_dimensions)
        .collect::<Vec<_>>();
    assert_eq!(arcs.len(), 1);
    assert!((arcs[0].radius - 100.).abs() < 1e-6);
    assert!(geometry_ops::offset(&joined, 250.).is_err());
}
#[test]
fn split_preserves_curves_sections_floor_ownership_and_undo() {
    let mut app = fixture();
    app.contours.truncate(1);
    app.contours[0].kind = Kind::Beam;
    app.contours[0].points.push([1000., 1000.]);
    app.contours[0].mesh_size_mm = 250.;
    app.stiffnesses.assignments.insert(1, 3);
    app.building.enabled = true;
    app.building.floors.push(building::Floor {
        id: 2,
        name: "Этаж 2".into(),
        elevation_mm: 3000.,
        height_mm: 3000.,
    });
    app.sync_building_objects();
    app.replicate_contours_to_floors(&[1], &std::collections::BTreeSet::from([1, 2]))
        .unwrap();
    let before = app.contours.clone();
    let depth = app.history.len();
    app.select_only(Some(1));
    app.cad_split_selected().unwrap();
    assert_eq!(app.contours.len(), 4);
    assert_eq!(app.history.len(), depth + 1);
    assert!(app.contours.iter().all(|c| c.points.len() == 2
        && c.mesh_size_mm == 250.
        && app.stiffnesses.assignments.get(&c.id) == Some(&3)));
    let groups = app
        .contours
        .iter()
        .filter_map(|c| c.placement.floor_group)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(groups.len(), 2);
    for group in groups {
        let floors = app
            .contours
            .iter()
            .filter(|c| c.placement.floor_group == Some(group))
            .map(|c| app.building.owner(c.id))
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(floors, std::collections::BTreeSet::from([1, 2]));
    }
    app.undo();
    assert_eq!(app.contours, before);
}
#[test]
fn offset_copy_and_move_propagate_links_and_obey_remote_locks() {
    let mut app = fixture();
    app.contours.truncate(1);
    app.building.enabled = true;
    app.building.floors.push(building::Floor {
        id: 2,
        name: "Этаж 2".into(),
        elevation_mm: 3000.,
        height_mm: 3000.,
    });
    app.sync_building_objects();
    app.replicate_contours_to_floors(&[1], &std::collections::BTreeSet::from([1, 2]))
        .unwrap();
    let before = app.contours.clone();
    let depth = app.history.len();
    app.cad_edit.copy = false;
    app.cad_apply_offset(hit(1, [500., 0.]), 100.).unwrap();
    assert!(app
        .contours
        .iter()
        .all(|c| c.points == vec![[0., 100.], [1000., 100.]]));
    assert_eq!(app.history.len(), depth + 1);
    app.undo();
    assert_eq!(app.contours, before);
    app.cad_edit.copy = true;
    app.cad_apply_offset(hit(1, [500., 0.]), -100.).unwrap();
    assert_eq!(app.contours.len(), 4);
    assert!(before.iter().all(|c| app.contours.contains(c)));
    app.undo();
    assert_eq!(app.contours, before);
    app.contours[1].placement.movement_locked = true;
    app.sync_building_objects();
    let locked = app.contours.clone();
    let depth = app.history.len();
    app.cad_edit.copy = false;
    assert!(app.cad_apply_offset(hit(1, [500., 0.]), 100.).is_err());
    assert_eq!(app.contours, locked);
    assert_eq!(app.history.len(), depth);
}
#[test]
fn split_free_beam_keeps_vertex_z_and_round_fillet_never_flattens_it() {
    let mut c = line(1, vec![[0., 0.], [1000., 0.], [2000., 500.]]);
    c.kind = Kind::Beam;
    c.placement.beam_z_mm = Some(vec![0., 1000., 3000.]);
    let parts = geometry_ops::split(&c).unwrap();
    assert_eq!(parts[0].placement.beam_z_mm, Some(vec![0., 1000.]));
    assert_eq!(parts[1].placement.beam_z_mm, Some(vec![1000., 3000.]));
    let mut app = fixture();
    app.contours[0] = c;
    let before = app.contours.clone();
    assert!(app
        .cad_apply_fillet(hit(1, [500., 0.]), hit(2, [1500., 1000.]))
        .is_err());
    assert_eq!(app.contours, before);
}

#[test]
fn ribbon_join_shares_sections_across_linked_floors_and_respects_hidden_selection() {
    let mut app = fixture();
    app.contours[1].points = vec![[2000., 1000.], [1000., 1000.]];
    app.contours
        .push(line(3, vec![[1000., 1000.], [1000., 0.]]));
    app.next_id = 4;
    for c in &mut app.contours {
        c.kind = Kind::Beam;
    }
    let entry = app.stiffnesses.entries[&3].clone();
    let mut alias = entry.clone();
    alias.name = "Та же геометрия с другим именем".into();
    app.stiffnesses.entries.insert(99, alias);
    app.stiffnesses.assignments.insert(1, 3);
    app.stiffnesses.assignments.insert(2, 99);
    app.stiffnesses.assignments.insert(3, 99);
    app.building.enabled = true;
    app.spatial.enabled = true;
    app.selection_all_floors = true;
    app.building.floors.push(building::Floor {
        id: 2,
        name: "Этаж 2".into(),
        elevation_mm: 3000.,
        height_mm: 3000.,
    });
    app.sync_building_objects();
    app.replicate_contours_to_floors(&[1, 2, 3], &std::collections::BTreeSet::from([1, 2]))
        .unwrap();
    let before = app.contours.clone();
    let depth = app.history.len();
    let all = before.iter().rev().map(|c| c.id);
    app.select_ids(all, egui::Modifiers::NONE);
    app.cad_join_selected().unwrap();
    assert_eq!(app.contours.len(), 2);
    assert_eq!(app.history.len(), depth + 1);
    let expected = [[0., 0.], [1000., 0.], [1000., 1000.], [2000., 1000.]];
    assert!(app.contours.iter().all(|c| c.points == expected));
    assert!(app
        .contours
        .iter()
        .all(|c| c.placement.floor_group == Some(1)));
    app.undo();
    assert_eq!(app.contours, before);
    app.select_ids([1, 2, 3], egui::Modifiers::NONE);
    app.selection_filter[selection::KINDS
        .iter()
        .position(|k| *k == Kind::Beam)
        .unwrap()] = false;
    assert!(app.cad_join_selected().is_err());
    assert_eq!(app.contours, before);
}

#[test]
fn ribbon_join_rejects_a_branch_gap_or_closed_chain_without_partial_edits() {
    for (a, b) in [
        ([1000., 0.], [500., 500.]),
        ([1500., 500.], [2000., 500.]),
        ([1000., 1000.], [0., 0.]),
    ] {
        let mut app = fixture();
        app.contours[1].points = vec![[1000., 0.], [1000., 1000.]];
        app.contours.push(line(3, vec![a, b]));
        app.next_id = 4;
        app.select_ids([1, 2, 3], egui::Modifiers::NONE);
        let before = app.contours.clone();
        assert!(app.cad_join_selected().is_err());
        assert_eq!(app.contours, before);
        assert!(app.history.is_empty());
    }
}

fn frame(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> Rect {
    let mut rect = Rect::NOTHING;
    let _ = crate::plan_trace::headless::ui(
        &ctx,
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800., 600.))),
            events,
            ..Default::default()
        },
        |root| {
            egui::CentralPanel::default().show(root, |ui| {
                app.canvas(ui);
                rect = app.dynamic_rect.unwrap();
            });
        },
    );
    rect
}
fn click(app: &mut App, ctx: &egui::Context, at: Pos2) {
    for pressed in [true, false] {
        frame(
            app,
            ctx,
            vec![
                egui::Event::PointerMoved(at),
                egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
}
#[test]
fn remove_vertices_clicks_keep_the_selection_until_undo() {
    let mut app = fixture();
    app.contours = vec![
        square(),
        line(2, vec![[1500., 500.], [1750., 200.], [2000., 500.]]),
        line(3, vec![[1500., 1000.], [1750., 900.], [2000., 1000.]]),
    ];
    app.next_id = 4;
    app.rebuild_index();
    app.fit = false;
    app.camera.center = [1000., 500.];
    app.camera.zoom = 0.25;
    let ctx = egui::Context::default();
    let rect = frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    app.select_ids([1, 2], egui::Modifiers::NONE);
    app.request_edit_command(command_line::Command::RemoveVertices);
    assert!(app.command_active(command_line::Command::RemoveVertices));
    let at = |app: &App, point| app.camera.screen(point, rect);
    let selected_slab_vertex = at(&app, [1000., 0.]);
    let selected_line_vertex = at(&app, [1750., 200.]);
    let unselected_vertex = at(&app, [1750., 900.]);
    let before = app.contours.clone();
    let depth = app.history.len();
    click(&mut app, &ctx, unselected_vertex);
    assert_eq!(app.contours, before);
    click(&mut app, &ctx, selected_slab_vertex);
    click(&mut app, &ctx, selected_line_vertex);
    assert_eq!(
        app.contours[0].points,
        vec![[0., 0.], [1000., 1000.], [0., 1000.]]
    );
    assert_eq!(app.contours[1].points, vec![[1500., 500.], [2000., 500.]]);
    assert_eq!(app.contours[2], before[2]);
    assert!(app.is_selected(1) && app.is_selected(2));
    assert!(app.command_active(command_line::Command::RemoveVertices));
    let minimum = at(&app, [1500., 500.]);
    click(&mut app, &ctx, minimum);
    assert_eq!(app.history.len(), depth + 2);
    app.press_undo_after_control_release();
    assert_eq!(app.contours[0].points.len(), 3);
    assert_eq!(app.contours[1], before[1]);
    app.press_undo_after_control_release();
    assert_eq!(app.contours, before);
}

#[test]
fn remove_vertices_keeps_a_rounded_corner_and_linked_contours() {
    let mut app = fixture();
    app.contours = vec![geometry_ops::fillet_corner(&square(), 0, 1, 120.).unwrap()];
    app.building.enabled = true;
    app.building.floors.push(building::Floor {
        id: 2,
        name: "Этаж 2".into(),
        elevation_mm: 3000.,
        height_mm: 3000.,
    });
    app.sync_building_objects();
    app.replicate_contours_to_floors(&[1], &std::collections::BTreeSet::from([1, 2]))
        .unwrap();
    let before = app.contours.clone();
    let radius = |c: &Contour| {
        c.curves
            .iter()
            .find_map(Curve::arc_dimensions)
            .unwrap()
            .radius
    };
    let index = app.contours[0]
        .handles()
        .iter()
        .position(|p| *p == [0., 1000.])
        .unwrap();
    app.select_only(Some(1));
    app.cad_begin(Tool::RemoveVertices);
    app.cad_remove_vertex(1, index).unwrap();
    for (c, old) in app.contours.iter().zip(&before) {
        assert!(!c.handles().contains(&[0., 1000.]));
        assert_eq!(radius(c), radius(old));
        assert_eq!(c.placement.floor_group, old.placement.floor_group);
    }
    app.undo();
    assert_eq!(app.contours, before);
}

#[test]
fn remove_vertex_in_3d_uses_projected_free_beam_height() {
    let mut app = fixture();
    let beam = &mut app.contours[0];
    beam.kind = Kind::Beam;
    beam.points.push([1200., 500.]);
    beam.placement.beam_z_mm = Some(vec![0., 1200., 2500.]);
    app.spatial.enabled = true;
    app.select_only(Some(1));
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(500.));
    let project = |[x, y, z]: [f64; 3]| (egui::pos2(20. + x as f32 / 10., 20. + z as f32 / 10.), y);
    let at = project([1000., 0., 1200.]).0;
    let (id, index, _) = app
        .cad_vertex_target(at, rect, &project, None, |_| {})
        .unwrap();
    assert_eq!((id, index), (1, 1));
    app.cad_remove_vertex(id, index).unwrap();
    assert_eq!(app.contours[0].placement.beam_z_mm, Some(vec![0., 2500.]));
}

#[test]
fn real_canvas_fillet_clicks_preview_cancel_and_undo_do_not_start_vertex_drag() {
    let mut app = fixture();
    app.fit = false;
    app.camera.center = [750., 700.];
    app.camera.zoom = 0.25;
    let ctx = egui::Context::default();
    let rect = frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    let a = app.camera.screen([500., 0.], rect);
    let b = app.camera.screen([1500., 1000.], rect);
    let before = app.contours.clone();
    let depth = app.history.len();
    if let Some(path) = std::env::var_os("FEM_CAD_EDIT_PROJECT") {
        app.write_soil_project(std::path::Path::new(&path)).unwrap();
    }
    app.cad_begin(Tool::Fillet);
    click(&mut app, &ctx, a);
    assert!(app.cad_edit.operation.as_ref().unwrap().first.is_some());
    frame(&mut app, &ctx, vec![egui::Event::PointerMoved(b)]);
    assert_eq!(app.contours, before);
    assert_eq!(app.history.len(), depth);
    assert!(app.drag.is_none());
    app.cancel();
    assert_eq!(app.contours, before);
    assert_eq!(app.history.len(), depth);
    app.cad_begin(Tool::Fillet);
    click(&mut app, &ctx, a);
    click(&mut app, &ctx, b);
    assert_eq!(app.contours.len(), 1);
    assert_eq!(app.history.len(), depth + 1);
    assert!(app.drag.is_none());
    app.undo();
    assert_eq!(app.contours, before);
}
#[test]
fn real_canvas_offset_waits_for_side_and_copy_option_controls_identity() {
    for copy in [false, true] {
        let mut app = fixture();
        app.fit = false;
        app.camera.center = [750., 700.];
        app.camera.zoom = 0.25;
        app.cad_edit.copy = copy;
        let ctx = egui::Context::default();
        let rect = frame(&mut app, &ctx, vec![]);
        frame(&mut app, &ctx, vec![]);
        let a = app.camera.screen([500., 0.], rect);
        let side = app.camera.screen([500., 300.], rect);
        let before = app.contours.clone();
        let depth = app.history.len();
        app.cad_begin(Tool::Offset);
        click(&mut app, &ctx, a);
        frame(&mut app, &ctx, vec![egui::Event::PointerMoved(side)]);
        assert_eq!(app.contours, before);
        assert_eq!(app.history.len(), depth);
        click(&mut app, &ctx, side);
        assert_eq!(app.contours.len(), if copy { 3 } else { 2 });
        assert!(app
            .contours
            .iter()
            .any(|c| c.points == vec![[0., 100.], [1000., 100.]]));
        assert_eq!(app.history.len(), depth + 1);
        app.undo();
        assert_eq!(app.contours, before);
    }
}

#[test]
fn joining_reversed_normal_line_load_never_reverses_the_physical_force() {
    use crate::plan_trace::loads::{Direction, ForceUnits, LoadData, Magnitude};
    let mut app = fixture();
    app.contours[1].points = vec![[2000., 0.], [1000., 0.]];
    for c in &mut app.contours {
        c.kind = Kind::LoadLine;
        c.load = Some(LoadData {
            direction: Direction::NormalXoy,
            moment: false,
            additive: false,
            name: String::new(),
            mesh_constraint: false,
            case_id: 1,
            magnitude: Magnitude {
                value: 1.,
                units: ForceUnits::TonForce,
            },
            closed: false,
        });
    }
    app.select_ids([1, 2], egui::Modifiers::NONE);
    let before = app.contours.clone();
    assert!(app.cad_join_selected().is_err());
    assert_eq!(app.contours, before);
    app.contours[1].load.as_mut().unwrap().magnitude.value = -1.;
    app.cad_join_selected().unwrap();
    assert_eq!(app.contours.len(), 1);
    assert_eq!(app.contours[0].load.as_ref().unwrap().magnitude.value, 1.);
}

#[test]
fn spatial_pointer_offset_uses_the_picked_level_without_flattening_or_dragging() {
    let mut app = fixture();
    app.building.enabled = true;
    app.building.floors[0].elevation_mm = 3000.;
    app.sync_building_objects();
    app.spatial.enabled = true;
    app.cad_edit.copy = false;
    app.cad_begin(Tool::Offset);
    let ctx = egui::Context::default();
    let project = |p: [f64; 3]| {
        (
            Pos2::new(
                (100. + p[0] * 0.2 + p[2] * 0.02) as f32,
                (500. - p[1] * 0.2 + p[2] * 0.01) as f32,
            ),
            p[2],
        )
    };
    let run = |app: &mut App, events: Vec<egui::Event>| {
        let _ = crate::plan_trace::headless::ui(
            &ctx,
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800., 600.))),
                events,
                ..Default::default()
            },
            |root| {
                egui::CentralPanel::default().show(root, |ui| {
                    let (rect, response) =
                        ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
                    app.cad_canvas(
                        ui,
                        &response,
                        rect,
                        response.hover_pos(),
                        &project,
                        &|p, z| {
                            spatial_edit::plane_camera(&project, z)
                                .map(|camera| camera.world(p, rect))
                        },
                        None,
                    );
                });
            },
        );
    };
    run(&mut app, vec![]);
    run(&mut app, vec![]);
    app.sections.planes[0].enabled = true;
    app.sections.planes[0].offset_mm = 10000.;
    let hidden = project([500., 0., 3000.]).0;
    for pressed in [true, false] {
        run(
            &mut app,
            vec![
                egui::Event::PointerMoved(hidden),
                egui::Event::PointerButton {
                    pos: hidden,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    assert!(app.cad_edit.operation.as_ref().unwrap().first.is_none());
    app.sections.planes[0].enabled = false;
    let before = app.contours.clone();
    let depth = app.history.len();
    for p in [[500., 0., 3000.], [500., 300., 3000.]] {
        let at = project(p).0;
        for pressed in [true, false] {
            run(
                &mut app,
                vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
    }
    assert_eq!(app.contours[0].points, vec![[0., 100.], [1000., 100.]]);
    assert_eq!(app.source_heights(&app.contours[0]), vec![3000.]);
    assert_eq!(app.history.len(), depth + 1);
    assert!(app.drag.is_none());
    app.undo();
    assert_eq!(app.contours, before);
}
