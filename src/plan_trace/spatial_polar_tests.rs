use super::*;

fn project([x, y, z]: [f64; 3]) -> (Pos2, f64) {
    (
        egui::pos2(
            200. + (x * 0.05 + y * 0.02) as f32,
            600. - (y * 0.04 + z * 0.08) as f32,
        ),
        z,
    )
}
fn setup(z: f64) -> App {
    let mut app = App::new_project();
    app.begin(Kind::Column);
    app.sketch_click([1000., 1000.], false);
    app.cancel();
    let column = app.contours[0].id;
    if z < 0. {
        app.contours[0].placement.bottom.offset_mm = z;
    }
    for (points, level) in [
        ([[2000., 0.], [2000., 2000.]], z),
        ([[3000., 1000.], [3500., 1000.]], z + 1000.),
    ] {
        app.begin(Kind::Auxiliary);
        for p in points {
            app.sketch_click(p, false);
        }
        app.finish();
        app.cancel();
        app.contours.last_mut().unwrap().placement.slab.offset_mm = level;
    }
    app.sync_building_objects();
    app.spatial.enabled = true;
    app.snap_settings.grid_nodes = false;
    app.snap_settings.polar = true;
    app.snap_settings.angle_step = 90.;
    app.select_only(Some(column));
    app.begin_scaling(Mode::Move);
    app
}
fn frame(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) -> egui::FullOutput {
    crate::plan_trace::headless::ui(
        &ctx,
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1000., 800.))),
            events,
            ..Default::default()
        },
        |root| {
            egui::CentralPanel::default().show(root, |ui| {
                let (rect, response) =
                    ui.allocate_exact_size(ui.available_size(), egui::Sense::click());
                app.spatial_source_interaction(ui, &response, rect, &project, 0., &[], None);
            });
        },
    )
}
fn click(app: &mut App, ctx: &egui::Context, p: Pos2) {
    for pressed in [true, false] {
        frame(
            app,
            ctx,
            vec![
                egui::Event::PointerMoved(p),
                egui::Event::PointerButton {
                    pos: p,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
}
fn marker_at(output: &egui::FullOutput, point: Pos2) -> bool {
    output.shapes.iter().any(|s| match &s.shape {
        egui::Shape::Circle(c) => {
            c.center.distance(point) < 0.1 && c.stroke.color == Color32::from_rgb(70, 235, 225)
        }
        egui::Shape::Rect(r) => {
            r.rect.center().distance(point) < 0.1
                && r.stroke.color == Color32::from_rgb(70, 235, 225)
        }
        _ => false,
    })
}

#[test]
fn picked_base_height_keeps_star_and_intersection_markers_on_its_plane() {
    for z in [3000., -500.] {
        let mut app = setup(z);
        let original = app.contours.clone();
        let camera = app.camera;
        let ctx = egui::Context::default();
        frame(&mut app, &ctx, vec![]);
        let base = project([1000., 1000., z]).0;
        click(&mut app, &ctx, base);
        assert_eq!(app.transform_plane_z(), Some(z));
        assert_eq!(app.transform_snap_anchor(), Some([1000., 1000.]));
        let target = project([2000., 1000., z]).0;
        let output = frame(&mut app, &ctx, vec![egui::Event::PointerMoved(target)]);
        assert!(output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r)
            if r.rect.center().distance(base)<0.1 && r.stroke.color==Color32::from_rgb(255,204,90))));
        assert!(
            marker_at(&output, target),
            "ray/edge intersection at base height {z}"
        );
        assert!(!marker_at(&output, project([2000., 1000., 0.]).0));
        // A vertex on another level supplies XY, while its marker stays on the base plane.
        let other = project([3000., 1000., z + 1000.]).0;
        let output = frame(&mut app, &ctx, vec![egui::Event::PointerMoved(other)]);
        assert_eq!(app.transform_plane_z(), Some(z));
        assert!(marker_at(&output, project([3000., 1000., z]).0));
        assert!(!marker_at(&output, other));
        assert_eq!(app.contours, original);
        assert_eq!(app.camera.plane, camera.plane);
        app.cancel();
        assert_eq!(app.transform_plane_z(), None);
    }
}

#[test]
fn an_unattached_base_point_uses_the_current_floor_without_reusing_previous_height() {
    let mut app = setup(3000.);
    let ctx = egui::Context::default();
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, project([1000., 1000., 3000.]).0);
    assert_eq!(app.transform_plane_z(), Some(3000.));
    app.cancel();
    app.select_only(Some(app.contours[0].id));
    app.begin_scaling(Mode::Move);
    frame(&mut app, &ctx, vec![]);
    click(&mut app, &ctx, project([6000., 3000., 0.]).0);
    assert_eq!(app.transform_plane_z(), Some(0.));
}

#[test]
fn saved_view_dwell_picks_transformed_cad_vertex_for_secondary_star() {
    for (moving, hidden) in [(false, false), (true, false), (true, true)] {
        let mut app = setup(0.);
        app.editing_views.data.items = vec![editing_views::Definition {
            id: 1,
            plane: sections::Plane {
                kind: Some(sections::Kind::Xoz),
                name: "Фасад".into(),
                offset_mm: -500.,
                ..Default::default()
            },
            depth_mm: 4000.,
        }];
        app.open_editing_view(1);
        let geometry = crate::plan_trace::import::from_bytes(
            b"0\nSECTION\n2\nENTITIES\n0\nLINE\n8\nCAD\n10\n0\n20\n0\n11\n700\n21\n500\n0\nENDSEC\n0\nEOF\n",
            "star.dxf",
        ).unwrap();
        app.underlays.push(crate::plan_trace::underlay::Underlay {
            id: 17,
            name: "Фасад.dwg".into(),
            visible: true,
            transparency: 0.,
            origin: [3600., 1800.],
            scale: 1.5,
            scale_y: Some(2.),
            angle_rad: 0.35,
            data: crate::plan_trace::underlay::Data::Dxf(geometry),
        });
        app.sync_underlays();
        app.building.underlay_views.insert(17, 1);
        let node = app.underlay_view_nodes(&app.underlays[0])[1];
        if hidden {
            app.layers.get_mut("#17 · CAD").unwrap().visible = false;
        }

        let view = app.editing_view_frame().unwrap();
        let project = |p: [f64; 3]| {
            let [u, v] = view.coords(p);
            (
                egui::pos2((100. + u * 0.1) as f32, (700. - v * 0.1) as f32),
                -p[1],
            )
        };
        let base = [1000., 0., 3000.];
        if moving {
            app.select_only(Some(app.contours[0].id));
            app.begin_scaling(Mode::Move);
            app.scaling_op.as_mut().unwrap().center = Some(view.coords(base));
        }
        let ctx = egui::Context::default();
        let pointer = project(node).0;
        let draw_star_at = |out: &egui::FullOutput, at: Pos2| {
            out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r)
                if r.rect.center().distance(at) < 0.1 && r.stroke.color == Color32::from_rgb(255, 204, 90)))
        };
        for (time, events) in [
            (0., vec![]),
            (0.2, vec![egui::Event::PointerMoved(pointer)]),
            (0.7, vec![]),
            (1.3, vec![]),
        ] {
            let out = crate::plan_trace::headless::ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1000., 800.))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |root| {
                    egui::CentralPanel::default().show(root, |ui| {
                        let (rect, response) = ui.allocate_exact_size(
                            ui.available_size(),
                            egui::Sense::click_and_drag(),
                        );
                        if moving {
                            app.spatial_source_interaction(
                                ui,
                                &response,
                                rect,
                                &project,
                                0.,
                                &[],
                                None,
                            );
                        } else {
                            app.paint_view_polar_hover(
                                ui,
                                rect,
                                response.hover_pos(),
                                &project,
                                &[],
                            );
                        }
                    });
                },
            );
            assert_eq!(draw_star_at(&out, pointer), time > 1.2 && !hidden);
            if moving && time > 1.2 {
                assert!(draw_star_at(&out, project(base).0));
            }
        }
    }
}
