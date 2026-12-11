//! Project-wide setting-out axes. Their geometry never enters the FE model.
use super::*;

pub(super) fn extend(points: [Point; 2], distance: f64) -> [Point; 2] {
    let [a, b] = points;
    let length = (b[0] - a[0]).hypot(b[1] - a[1]);
    if length <= 1e-9 || !length.is_finite() || !distance.is_finite() {
        return points;
    }
    let d = [
        (b[0] - a[0]) / length * distance,
        (b[1] - a[1]) / length * distance,
    ];
    [[a[0] - d[0], a[1] - d[1]], [b[0] + d[0], b[1] + d[1]]]
}
pub(super) fn display_segment(c: &Contour) -> Option<[Point; 2]> {
    (c.kind == Kind::Axis && c.points.len() == 2)
        .then(|| extend([c.points[0], c.points[1]], c.placement.axis_extension_mm))
}
pub(super) fn display_path(c: &Contour) -> Vec<Point> {
    display_segment(c).map_or_else(|| c.points.clone(), |p| p.to_vec())
}

pub(super) fn segments(a: (Pos2, f64), b: (Pos2, f64), rect: Rect) -> Vec<[(Pos2, f64); 2]> {
    let Some([start, end]) = clip_line(
        [a.0.x as f64, a.0.y as f64],
        [b.0.x as f64, b.0.y as f64],
        rect,
    ) else {
        return vec![];
    };
    let delta = [b.0.x as f64 - a.0.x as f64, b.0.y as f64 - a.0.y as f64];
    let l2 = delta[0] * delta[0] + delta[1] * delta[1];
    let depth = |p: Pos2| {
        if l2 > 0. {
            let t = ((p.x as f64 - a.0.x as f64) * delta[0]
                + (p.y as f64 - a.0.y as f64) * delta[1])
                / l2;
            a.1 + (b.1 - a.1) * t
        } else {
            a.1
        }
    };
    let (a, b) = ((start, depth(start)), (end, depth(end)));
    let length = a.0.distance(b.0);
    if length < 0.001 || !length.is_finite() {
        return vec![];
    }
    let at = |s: f32| {
        let t = (s / length).min(1.);
        (a.0.lerp(b.0, t), a.1 + (b.1 - a.1) * t as f64)
    };
    let mut out = vec![];
    let mut x = 0.;
    while x < length {
        for (offset, size) in [(0., 18.), (23., 3.)] {
            let s = x + offset;
            if s < length {
                out.push([at(s), at((s + size).min(length))]);
            }
        }
        x += 31.;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dashed_axes_are_clipped_before_generating_segments() {
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(800., 600.));
        let lines = segments(
            (egui::pos2(-1e10, 300.), 0.),
            (egui::pos2(1e10, 300.), 10.),
            rect,
        );
        assert!(!lines.is_empty() && lines.len() < 100);
        assert!(lines
            .iter()
            .flatten()
            .all(|p| rect.contains(p.0) && p.1.is_finite()));
    }
    fn fixture() -> App {
        let mut app = App::default();
        app.building.enabled = true;
        app.building.floors.push(building::Floor {
            id: 2,
            name: "Этаж 2".into(),
            elevation_mm: 3000.,
            height_mm: 3000.,
        });
        app.building.active = 2;
        app.begin(Kind::Axis);
        app.sketch_click([0., 0.], false);
        app.sketch_click([6000., 0.], false);
        app.cancel();
        app.sync_building_objects();
        app
    }
    #[test]
    fn axes_are_global_and_respect_explicit_visibility_and_selection() {
        let mut app = fixture();
        assert_eq!(app.contours.len(), 1);
        let axis = app.contours[0].clone();
        assert_eq!(axis.kind, Kind::Axis);
        assert_eq!(axis.name, "1");
        assert!(!app.building.contour_floors.contains_key(&axis.id));
        assert_eq!(app.source_heights(&axis), vec![3000.]);
        app.building.active = 1;
        assert_eq!(app.source_heights(&axis), vec![0.]);
        app.building.hidden_floors.extend([1, 2]);
        assert!(app.selectable(&axis));
        assert!(app.on_active_floor(&axis));
        assert!(!app.on_list_floor(&axis));
        assert!(
            serde_json::to_value(app.project_snapshot()).unwrap()["building"]["contour_floors"]
                .get(axis.id.to_string())
                .is_none()
        );
        app.selection_filter[15] = false;
        assert!(!app.selectable(&axis));
        app.selection_filter[15] = true;
        app.view_visibility.contours.insert(axis.id);
        assert!(!app.selectable(&axis));
        app.view_visibility.contours.clear();
        app.drawing_visibility.axes = false;
        assert!(!app.selectable(&axis));
    }
    #[test]
    fn axes_are_annotation_geometry_with_one_undo() {
        let mut app = fixture();
        let axis = app.contours[0].clone();
        assert!(!axis.kind.affects_calculation());
        assert!(!axis.is_mesh_input());
        assert!(model::same_mesh_input(&[], &app.contours));
        let mut bad = axis.clone();
        bad.points.push([7000., 0.]);
        assert!(model::validate_candidate(&[], &bad).is_err());
        app.undo();
        assert!(app.contours.is_empty());
    }
    #[test]
    fn spatial_axes_follow_the_active_floor_for_drawing_creation_and_snapping() {
        let mut app = fixture();
        app.spatial.enabled = true;
        let original = app.contours.clone();
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(800., 600.));
        for (floor, z) in [(2, 3000.), (1, 0.), (2, 3000.)] {
            app.building.active = floor;
            let points = std::cell::RefCell::new(Vec::new());
            let project = |p: [f64; 3]| {
                points.borrow_mut().push(p);
                (
                    egui::pos2(
                        (100. + p[0] * 0.05) as f32,
                        (300. - p[1] * 0.05 - p[2] * 0.03) as f32,
                    ),
                    p[2],
                )
            };
            let vertices = app.spatial_source_line_vertices(&project, rect, &[]);
            assert!(!vertices.is_empty());
            assert!(points.borrow().iter().all(|p| p[2] == z));
            let at = project([0., 0., z]).0;
            let hit = app
                .spatial_vertex_snap(at, &project, &[], rect, None)
                .unwrap();
            assert_eq!(hit.1, [0., 0., z]);
            app.mode = Some(Kind::Axis);
            assert_eq!(app.spatial_construction_z(), z);
            app.mode = None;
            assert_eq!(app.contours, original);
            assert!(!app.building.contour_floors.contains_key(&original[0].id));
        }
    }
    #[test]
    fn axes_have_a_separate_lock_and_survive_automatic_locks() {
        let mut app = fixture();
        app.set_kind_lock(Kind::Axis, true);
        assert!(app.is_kind_locked(Kind::Axis));
        app.remember_manual_locks();
        app.set_contour_lock(false);
        app.restore_manual_locks();
        assert!(app.is_kind_locked(Kind::Axis));
        assert!(!app.is_kind_locked(Kind::Auxiliary));
    }
}

impl App {
    pub(super) fn axis_button(&self, ui: &mut egui::Ui, enabled: bool) -> egui::Response {
        let response = ui.add_enabled(
            enabled,
            egui::Button::new("")
                .min_size(egui::Vec2::splat(34.))
                .selected(self.mode == Some(Kind::Axis)),
        );
        let p = ui.painter();
        let r = response.rect.shrink(6.);
        let ink = ui.visuals().text_color();
        let a = r.left_bottom() + egui::vec2(4., -4.);
        let b = r.right_top();
        p.line_segment([a, b], Stroke::new(1.5, ink));
        p.circle_filled(a, 5., ui.visuals().panel_fill);
        p.circle_stroke(a, 5., Stroke::new(1.5, ink));
        p.text(
            a,
            egui::Align2::CENTER_CENTER,
            "1",
            egui::FontId::proportional(8.),
            ink,
        );
        response
    }
    fn axis_label(&self, painter: &egui::Painter, c: &Contour, at: Pos2, ink: Color32) {
        painter.circle_filled(at, 11., self.canvas_background());
        painter.circle_stroke(at, 11., Stroke::new(c.line_width(1.), ink));
        let label = if c.name.trim().is_empty() {
            c.id.to_string()
        } else {
            c.name.clone()
        };
        painter.text(
            at,
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(12.),
            ink,
        );
    }
    pub(super) fn paint_axis_2d(
        &self,
        painter: &egui::Painter,
        c: &Contour,
        camera: Camera,
        rect: Rect,
        stroke: Stroke,
    ) {
        if c.points.len() != 2 {
            return;
        }
        let points = display_segment(c).unwrap();
        let [a, b] = [
            camera.screen(points[0], rect),
            camera.screen(points[1], rect),
        ];
        for [a, b] in segments((a, 0.), (b, 0.), rect) {
            painter.line_segment([a.0, b.0], stroke);
        }
        for at in [a, b].into_iter().filter(|p| rect.expand(12.).contains(*p)) {
            self.axis_label(painter, c, at, stroke.color);
        }
    }
    pub(super) fn paint_spatial_axis_labels(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        occlusion: Option<&spatial_results::Occlusion>,
    ) {
        if !self.drawing_visibility.axes {
            return;
        }
        for c in self
            .contours
            .iter()
            .filter(|c| c.kind == Kind::Axis && self.contour_visible(c))
        {
            for p in display_segment(c).into_iter().flatten() {
                let world = [p[0], p[1], self.source_heights(c)[0]];
                let q = project(world);
                if rect.contains(q.0)
                    && self.sections.contains(world)
                    && occlusion.is_none_or(|o| o.visible(q.0, q.1))
                {
                    self.axis_label(painter, c, q.0, self.source_ink(c));
                }
            }
        }
    }
    pub(super) fn axis_tree(&mut self, ui: &mut egui::Ui) {
        let items = self
            .contours
            .iter()
            .filter(|c| c.kind == Kind::Axis)
            .map(|c| (c.id, c.display_name()))
            .collect::<Vec<_>>();
        let mut selection = None;
        let header = egui::CollapsingHeader::new(format!("Оси ({})", items.len()))
            .id_salt("project_axes")
            .show(ui, |ui| {
                for (id, name) in &items {
                    let row = ui.selectable_label(self.is_selected(*id), name);
                    if row.clicked() {
                        selection = Some(vec![*id]);
                    }
                    row.context_menu(|ui| {
                        if ui.button("Выделить").clicked() {
                            selection = Some(vec![*id]);
                            ui.close_menu();
                        }
                    });
                }
            });
        header.header_response.context_menu(|ui| {
            if ui.button("Выделить").clicked() {
                selection = Some(items.iter().map(|i| i.0).collect());
                ui.close_menu();
            }
            for (label, hidden) in [("Показать", false), ("Скрыть", true)] {
                if ui.button(label).clicked() {
                    for (id, _) in &items {
                        if hidden {
                            self.view_visibility.contours.insert(*id);
                        } else {
                            self.view_visibility.contours.remove(id);
                        }
                    }
                    self.view_visibility_changed();
                    ui.close_menu();
                }
            }
        });
        if let Some(ids) = selection {
            self.select_contour_tree(ids);
        }
    }
}
