use super::*;
use crate::plan_trace::underlay::{map_label, Data, Transform};
#[derive(Clone)]
pub(super) struct Change {
    pub id: u64,
    transform: Transform,
    pub(super) history: usize,
    deleted: Vec<(
        usize,
        crate::plan_trace::underlay::Underlay,
        Option<u64>,
        Option<f64>,
        Option<u64>,
    )>,
    grouped: bool,
    replaced: Option<(Drawing, BTreeMap<String, LayerStyle>)>,
}
pub(super) struct Drag {
    pub(super) before: Change,
    anchor: Point,
    corner: Option<usize>,
    bounds: [Point; 4],
}
impl App {
    pub(super) fn replace_cad_underlay(
        &mut self,
        id: u64,
        mut next: Drawing,
    ) -> Result<(), String> {
        if self.input_locked || self.underlays_locked || self.underlay_drag.is_some() {
            return Err("Сначала завершите редактирование и снимите блокировку подложек".into());
        }
        let object = self
            .underlays
            .iter_mut()
            .find(|u| u.id == id)
            .ok_or("Подложка удалена")?;
        let transform = object.transform();
        let Data::Dxf(drawing) = &mut object.data else {
            return Err("Для обновления выберите подложку DXF/DWG".into());
        };
        if next.bounds().is_none() {
            return Err("В файле нет геометрии подложки".into());
        }
        let name = object.name.clone();
        next.name.clone_from(&drawing.name);
        let prefix = format!("#{id} · ");
        let styles = self
            .layers
            .iter()
            .filter(|(key, _)| key.starts_with(&prefix))
            .map(|(key, style)| (key.clone(), style.clone()))
            .collect();
        for layer in &next.layers {
            if let Some(style) = self.layers.get_mut(&format!("{prefix}{}", layer.name)) {
                style.original = layer.color.rgb();
            }
        }
        let before = std::mem::replace(drawing, next);
        self.underlay_history.push(Change {
            id,
            transform,
            history: self.history.len(),
            deleted: vec![],
            grouped: false,
            replaced: Some((before, styles)),
        });
        self.sync_underlays();
        self.status = format!("Подложка «{name}» обновлена. Ctrl+Z — отменить");
        Ok(())
    }

    pub(super) fn spatial_underlay_edit(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        rect: Rect,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        projected: &[(Pos2, f64)],
    ) -> bool {
        if self.input_locked || self.underlays_locked {
            self.cancel_underlay_drag();
            return false;
        }
        if self.mode.is_some()
            || self.clipboard_op.is_some()
            || self.scaling_op.is_some()
            || self.measurements.active
            || self.drag.is_some()
            || self.arc_placement.is_some()
        {
            return false;
        }
        let Some(u) = self
            .selected_underlay
            .and_then(|id| self.underlays.iter().find(|u| u.id == id))
            .filter(|u| self.underlay_selectable(u))
        else {
            self.cancel_underlay_drag();
            return false;
        };
        let z = self.underlay_z(u.id);
        let Some(bounds) = self.underlay_corners(u.id) else {
            return false;
        };
        let Some(camera) = self.underlay_view_frame(u.id).map_or_else(
            || spatial_edit::plane_camera(project, z),
            |f| f.camera_at(project, self.underlay_world(u.id, u.origin)),
        ) else {
            return false;
        };
        let occlusion = self
            .spatial
            .cache
            .as_ref()
            .map(|s| spatial_results::Occlusion::new_visible(rect, &s.4, projected, self));
        let visible = |p: Point| {
            let world = self.underlay_world(u.id, p);
            let q = project(world);
            self.sections.contains(world)
                && rect.contains(q.0)
                && occlusion.as_ref().is_none_or(|o| o.visible(q.0, q.1))
        };
        let pointer = response
            .hover_pos()
            .filter(|p| !self.toolbar_rect.is_some_and(|r| r.contains(*p)));
        let hovered = pointer.filter(|p| {
            let corner = bounds
                .iter()
                .find(|&&q| project(self.underlay_world(u.id, q)).0.distance(*p) <= 10.);
            visible(corner.copied().unwrap_or_else(|| camera.world(*p, rect)))
        });
        for p in bounds.into_iter().filter(|&p| visible(p)) {
            let at = project(self.underlay_world(u.id, p)).0;
            let hot = hovered.is_some_and(|p| p.distance(at) <= 10.);
            ui.painter().rect_filled(
                Rect::from_center_size(at, Vec2::splat(if hot { 11. } else { 8. })),
                0.,
                if hot { Color32::WHITE } else { Color32::YELLOW },
            );
        }
        if ui.input(|i| i.modifiers.shift || i.modifiers.ctrl) && self.underlay_drag.is_none() {
            return false;
        }
        let snap = pointer.and_then(|p| {
            self.spatial_snap_without_underlay(p, project, projected, rect, Some(u.id))
        });
        let target = snap.map(|(_, world)| {
            self.underlay_view_frame(u.id)
                .map_or([world[0], world[1]], |f| f.coords(world))
        });
        if let Some((_, world)) = snap {
            ui.painter().circle_stroke(
                project(world).0,
                5.,
                Stroke::new(1.7_f32, Color32::from_rgb(70, 235, 225)),
            );
        }
        let saved = self.camera;
        self.camera = camera;
        let handled = self.handle_underlay_drag(ui, response, rect, hovered, target);
        self.camera = saved;
        if handled {
            self.spatial.lock_edit_camera();
        }
        handled
    }
    pub(super) fn underlay_corners(&self, id: u64) -> Option<[Point; 4]> {
        let u = self
            .underlays
            .iter()
            .find(|u| u.id == id && u.visible && self.show_dxf)?;
        let [x0, y0, x1, y1] = self.cached_underlay_bounds(u)?;
        Some([[x0, y0], [x1, y0], [x1, y1], [x0, y1]].map(|p| u.point(p)))
    }
    pub(super) fn select_underlay(&mut self, id: u64) {
        if self.underlay_corners(id).is_none()
            || !self
                .underlays
                .iter()
                .any(|u| u.id == id && self.underlay_selectable(u))
        {
            return;
        }
        self.cancel();
        self.select_scene([], [id], egui::Modifiers::default());
    }
    pub(super) fn hit_underlay(&self, p: Point) -> Option<u64> {
        if !self.show_dxf {
            return None;
        }
        self.underlays
            .iter()
            .rev()
            .find(|u| self.underlay_selectable(u) && u.contains(p))
            .map(|u| u.id)
    }
    pub(super) fn set_underlay_transform(&mut self, id: u64, transform: Transform) {
        let Some(u) = self.underlays.iter_mut().find(|u| u.id == id) else {
            return;
        };
        let previous = u.transform();
        if previous == transform {
            return;
        }
        u.set_transform(transform);
        // Keep the merged DXF display proxy current without rebuilding its snap
        // index per mouse event. The immutable source is resampled once on release.
        if let Some(d) = &mut self.drawing {
            let prefix = format!("#{id} · ");
            let point = |p| transform.point(previous.inverse(p));
            let vector = |p| transform.vector(previous.inverse_vector(p));
            for path in d.paths.iter_mut().filter(|p| p.layer.starts_with(&prefix)) {
                for p in &mut path.points {
                    *p = point(*p);
                }
            }
            for (triangles, _, layer) in &mut d.fills {
                if layer.starts_with(&prefix) {
                    for p in triangles.iter_mut().flatten() {
                        *p = point(*p);
                    }
                }
            }
            for (p, layer) in d.nodes.iter_mut().zip(&d.node_layers) {
                if layer.starts_with(&prefix) {
                    *p = point(*p);
                }
            }
            for label in d.labels.iter_mut().filter(|l| l.layer.starts_with(&prefix)) {
                map_label(label, point, vector);
            }
            for line in d
                .hatch_lines
                .iter_mut()
                .filter(|l| l.layer.starts_with(&prefix))
            {
                line.points = line.points.map(point);
            }
        }
    }
    pub(super) fn cancel_underlay_drag(&mut self) {
        if let Some(d) = self.underlay_drag.take() {
            self.set_underlay_transform(d.before.id, d.before.transform);
            self.sync_underlays();
        }
    }
    pub(super) fn remove_underlays(
        &mut self,
        ids: &std::collections::BTreeSet<u64>,
        grouped: bool,
    ) {
        if ids.is_empty() {
            return;
        }
        if self.input_locked || self.underlays_locked {
            self.status = "Подложки заблокированы".into();
            return;
        }
        let mut deleted = vec![];
        self.underlays = std::mem::take(&mut self.underlays)
            .into_iter()
            .enumerate()
            .filter_map(|(index, u)| {
                if ids.contains(&u.id) {
                    let floor = self.building.underlay_floors.get(&u.id).copied();
                    let offset = self.building.underlay_offsets.get(&u.id).copied();
                    let view = self.building.underlay_views.get(&u.id).copied();
                    deleted.push((index, u, floor, offset, view));
                    None
                } else {
                    Some(u)
                }
            })
            .collect();
        if deleted.is_empty() {
            return;
        }
        let id = deleted[0].1.id;
        self.underlay_history.push(Change {
            id,
            transform: Transform::default(),
            history: self.history.len(),
            deleted,
            grouped,
            replaced: None,
        });
        self.underlay_selection.retain(|id| !ids.contains(id));
        if self.selected_underlay.is_some_and(|id| ids.contains(&id)) {
            self.selected_underlay = self.underlay_selection.last().copied();
        }
        for id in ids {
            self.pdf_textures.remove(id);
        }
        self.sync_underlays();
        self.status = "Выделенные подложки удалены. Ctrl+Z — отменить".into();
    }
    pub(super) fn undo_underlay(&mut self) -> bool {
        if self
            .underlay_history
            .last()
            .is_none_or(|c| c.history < self.history.len())
        {
            return false;
        }
        if self.input_locked || self.underlays_locked {
            self.status = "Снимите блокировку подложек для отмены".into();
            return true;
        }
        if self.underlay_history.last().is_some_and(|c| c.grouped) && !self.undo_contour_edit() {
            return true;
        }
        let previous = self.underlay_history.pop().unwrap();
        if let Some((drawing, styles)) = previous.replaced {
            if let Some(u) = self.underlays.iter_mut().find(|u| u.id == previous.id) {
                u.data = Data::Dxf(drawing);
                let prefix = format!("#{} · ", previous.id);
                self.layers.retain(|key, _| !key.starts_with(&prefix));
                self.layers.extend(styles);
                self.sync_underlays();
                self.status = "Обновление подложки отменено".into();
            }
            return true;
        }
        if !previous.deleted.is_empty() {
            let mut ids = vec![];
            for (index, u, floor, offset, view) in previous.deleted {
                if let Some(view) =
                    view.filter(|id| self.editing_views.data.items.iter().any(|v| v.id == *id))
                {
                    self.building.underlay_views.insert(u.id, view);
                }
                if let Some(offset) = offset {
                    self.building.underlay_offsets.insert(u.id, offset);
                }
                if let Some(floor) = floor {
                    self.building.underlay_floors.insert(u.id, floor);
                }
                ids.push(u.id);
                self.underlays.insert(index.min(self.underlays.len()), u);
            }
            self.sync_underlays();
            self.select_scene([], ids, egui::Modifiers::NONE);
            self.status = "Удаление подложек отменено".into();
            return true;
        }
        if self.underlays.iter().any(|u| u.id == previous.id) {
            self.set_underlay_transform(previous.id, previous.transform);
            self.sync_underlays();
            self.selected_underlay = Some(previous.id);
        }
        true
    }
    pub(super) fn handle_underlay_drag(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        rect: Rect,
        hovered: Option<Pos2>,
        snapped: Option<Point>,
    ) -> bool {
        if self.underlays_locked || self.input_locked {
            self.cancel_underlay_drag();
            return false;
        }
        if self.scaling_op.is_some()
            || self.mode.is_some()
            || self.measurements.active
            || self.clipboard_op.is_some()
        {
            return false;
        }
        if let Some(id) = self.selected_underlay {
            if let Some(bounds) = self.underlay_corners(id) {
                if let Some(p) = hovered {
                    let corner = bounds
                        .iter()
                        .position(|&q| self.camera.screen(q, rect).distance(p) <= 10.);
                    let world = self.camera.world(p, rect);
                    let u = self.underlays.iter().find(|u| u.id == id).unwrap();
                    let inside = u.contains(world);
                    if corner.is_some() || inside {
                        ui.ctx().set_cursor_icon(if corner.is_some() {
                            egui::CursorIcon::ResizeNwSe
                        } else {
                            egui::CursorIcon::Grab
                        });
                        if ui.input(|i| i.pointer.primary_pressed()) {
                            self.underlay_drag = Some(Drag {
                                before: Change {
                                    id,
                                    transform: u.transform(),
                                    history: self.history.len(),
                                    deleted: vec![],
                                    grouped: false,
                                    replaced: None,
                                },
                                anchor: world,
                                corner,
                                bounds,
                            });
                        }
                    }
                }
            } else {
                self.selected_underlay = None;
            }
        }
        let moving = self.underlay_drag.is_some()
            && (response.dragged_by(egui::PointerButton::Primary)
                || response.drag_stopped_by(egui::PointerButton::Primary));
        if moving {
            if let (Some(d), Some(p)) =
                (&self.underlay_drag, ui.input(|i| i.pointer.interact_pos()))
            {
                let target = snapped.unwrap_or_else(|| self.camera.world(p, rect));
                let mut transform = d.before.transform;
                if let Some(corner) = d.corner {
                    let opposite = d.bounds[(corner + 2) % 4];
                    let v = [
                        d.bounds[corner][0] - opposite[0],
                        d.bounds[corner][1] - opposite[1],
                    ];
                    let length = v[0] * v[0] + v[1] * v[1];
                    let ratio = if length > 1e-24 {
                        ((target[0] - opposite[0]) * v[0] + (target[1] - opposite[1]) * v[1])
                            / length
                    } else {
                        1.
                    };
                    let scale_x = (transform.scale[0] * ratio.max(1e-6)).clamp(1e-9, 1e9);
                    let ratio = scale_x / transform.scale[0];
                    transform.origin = std::array::from_fn(|i| {
                        opposite[i] + (transform.origin[i] - opposite[i]) * ratio
                    });
                    transform.scale = transform.scale.map(|s| s * ratio);
                } else {
                    transform.origin =
                        std::array::from_fn(|i| transform.origin[i] + target[i] - d.anchor[i]);
                }
                if transform.validate().is_ok() {
                    let id = d.before.id;
                    self.set_underlay_transform(id, transform);
                }
            }
        }
        if !ui.input(|i| i.pointer.primary_down()) {
            if let Some(d) = self.underlay_drag.take() {
                if self
                    .underlays
                    .iter()
                    .any(|u| u.id == d.before.id && u.transform() != d.before.transform)
                {
                    self.underlay_history.push(d.before);
                    self.sync_underlays();
                }
            }
        }
        moving || self.underlay_drag.is_some()
    }
    pub(super) fn paint_underlay_selection(&self, painter: &egui::Painter, rect: Rect) {
        if self.mode.is_none()
            && self.drag.is_none()
            && self.clipboard_op.is_none()
            && self.scaling_op.is_none()
        {
            if let Some(pointer) = painter
                .ctx()
                .pointer_hover_pos()
                .filter(|p| rect.contains(*p) && !self.toolbar_rect.is_some_and(|r| r.contains(*p)))
            {
                if self.hover_pick.current().is_none() {
                    if let Some(id) = self.hit_underlay(self.camera.world(pointer, rect)) {
                        if let Some(corners) = self.underlay_corners(id) {
                            draw_path(
                                painter,
                                &corners,
                                true,
                                self.camera,
                                rect,
                                Stroke::new(1.5_f32, Color32::LIGHT_BLUE),
                            );
                        }
                    }
                }
            }
        }
        let ids = self
            .underlay_selection
            .iter()
            .copied()
            .chain(self.selected_underlay)
            .collect::<std::collections::BTreeSet<_>>();
        for id in ids {
            let Some(bounds) = self.underlay_corners(id) else {
                continue;
            };
            for i in 0..4 {
                if let Some(line) = clip_line(
                    self.camera.screen64(bounds[i], rect),
                    self.camera.screen64(bounds[(i + 1) % 4], rect),
                    rect,
                ) {
                    painter.extend(egui::Shape::dashed_line(
                        &line,
                        Stroke::new(1.5_f32, Color32::LIGHT_BLUE),
                        6.,
                        4.,
                    ));
                }
                let p = self.camera.screen(bounds[i], rect);
                if rect.contains(p) && !self.underlays_locked {
                    painter.rect_filled(
                        Rect::from_center_size(p, Vec2::splat(9.)),
                        0.,
                        Color32::LIGHT_BLUE,
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod delete_regression {
    use super::*;
    #[test]
    fn spatial_pdf_corner_resize_keeps_opposite_corner_and_can_be_undone() {
        use crate::plan_trace::underlay::{Data, Underlay};
        let mut app = App::new_project();
        app.spatial.enabled = true;
        let floor = app.building.active;
        app.building
            .floors
            .iter_mut()
            .find(|f| f.id == floor)
            .unwrap()
            .elevation_mm = 3000.;
        app.underlays.push(Underlay {
            id: 17,
            name: "rotated.pdf".into(),
            visible: true,
            transparency: 0.,
            origin: [500., 700.],
            scale: 2.,
            scale_y: Some(3.),
            angle_rad: 0.3,
            data: Data::Pdf {
                width: 1,
                height: 1,
                rgba: vec![255; 4],
                size_mm: [1000., 800.],
                page: 1,
                source: None,
            },
        });
        app.building.underlay_floors.insert(17, floor);
        app.selected_underlay = Some(17);
        let original = app.underlays[0].transform();
        let corners = app.underlays[0].corners().unwrap();
        let opposite = corners[2];
        let target: Point =
            std::array::from_fn(|i| opposite[i] + (corners[0][i] - opposite[i]) * 1.5);
        let project = |[x, y, z]: [f64; 3]| {
            (
                egui::pos2(
                    (100. + 0.1 * x + 0.025 * y) as f32,
                    (700. - 0.06 * y - 0.1 * z) as f32,
                ),
                z,
            )
        };
        let at = project([corners[0][0], corners[0][1], 3000.]).0;
        let to = project([target[0], target[1], 3000.]).0;
        let ctx = egui::Context::default();
        let frame = |app: &mut App, events| {
            crate::plan_trace::headless::ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1000., 800.))),
                    events,
                    ..Default::default()
                },
                |root| {
                    egui::CentralPanel::default().show(root, |ui| {
                        let (rect, response) = ui.allocate_exact_size(
                            ui.available_size(),
                            egui::Sense::click_and_drag(),
                        );
                        app.spatial_underlay_edit(ui, &response, rect, &project, &[]);
                    });
                },
            )
        };
        frame(&mut app, vec![]);
        let out = frame(&mut app, vec![egui::Event::PointerMoved(at)]);
        assert!(out.shapes.iter().any(|s| matches!(&s.shape,egui::Shape::Rect(r) if r.rect.center()==at && r.fill==Color32::WHITE)));
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(&mut app, vec![button(at, true)]);
        assert!(app.underlay_drag.is_some());
        frame(&mut app, vec![egui::Event::PointerMoved(to)]);
        frame(&mut app, vec![button(to, false)]);
        assert!(app.underlay_drag.is_none());
        assert!((app.underlays[0].scale - 3.).abs() < 1e-5);
        assert!((app.underlays[0].scale_y.unwrap() - 4.5).abs() < 1e-5);
        assert_eq!(app.underlays[0].angle_rad, original.angle);
        let resized = app.underlays[0].corners().unwrap();
        for i in 0..2 {
            assert!((resized[2][i] - opposite[i]).abs() < 1e-5);
        }
        assert_eq!(app.underlay_history.len(), 1);
        assert!(app.undo_underlay());
        assert_eq!(app.underlays[0].transform(), original);
        app.underlays_locked = true;
        let out = frame(
            &mut app,
            vec![egui::Event::PointerMoved(at), button(at, true)],
        );
        assert!(!out.shapes.iter().any(|s| matches!(&s.shape,egui::Shape::Rect(r) if r.rect.center()==at && r.fill==Color32::WHITE)));
        assert!(app.underlay_drag.is_none());
        frame(&mut app, vec![button(at, false)]);
        app.underlays_locked = false;
        app.underlays[0].visible = false;
        frame(&mut app, vec![button(at, true)]);
        assert!(app.underlay_drag.is_none());
    }
    #[test]
    fn delete_pdf_undo_keeps_data_order_and_floor() {
        let mut app = App::default();
        app.underlays.push(crate::plan_trace::underlay::Underlay {
            id: 17,
            name: "test.pdf".into(),
            visible: true,
            transparency: 0.25,
            origin: [10., 20.],
            scale: 2.,
            scale_y: None,
            angle_rad: 0.,
            data: crate::plan_trace::underlay::Data::Pdf {
                width: 1,
                height: 1,
                rgba: vec![10, 20, 30, 255],
                size_mm: [210., 297.],
                page: 1,
                source: None,
            },
        });
        app.building.underlay_floors.insert(17, 1);
        app.select_scene([], [17], egui::Modifiers::NONE);
        app.remove();
        assert!(app.underlays.is_empty());
        app.undo();
        assert_eq!(app.underlays.len(), 1);
        assert_eq!(app.underlays[0].id, 17);
        assert_eq!(app.underlays[0].origin, [10., 20.]);
        assert_eq!(app.building.underlay_floors[&17], 1);
        assert!(app.selected_underlay == Some(17));
    }

    #[test]
    fn hit_rotated_pdf_uses_its_actual_corners() {
        use crate::plan_trace::underlay::{Data, Underlay};
        let mut app = App::default();
        let underlay = Underlay {
            id: 17,
            name: "rotated.pdf".into(),
            visible: true,
            transparency: 0.,
            origin: [300., 400.],
            scale: 2.,
            scale_y: Some(3.),
            angle_rad: std::f64::consts::FRAC_PI_4,
            data: Data::Pdf {
                width: 1,
                height: 1,
                rgba: vec![255; 4],
                size_mm: [210., 297.],
                page: 1,
                source: None,
            },
        };
        let center = underlay.point([105., 148.5]);
        app.underlays.push(underlay);
        assert_eq!(app.hit_underlay(center), Some(17));
        assert_eq!(app.hit_underlay([300., 800.]), Some(17));
        assert_eq!(app.hit_underlay([-200., 420.]), None);
    }
}
