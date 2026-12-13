//! A wall void is drawn by its width on one straight parent edge. Its elevation
//! is relative to the actual wall bottom, independently of the picking plane.
use super::*;
use crate::plan_trace::wall_openings;

#[derive(Default)]
pub(super) struct State {
    pub segment: Option<usize>,
    hover_segment: Option<usize>,
    pub height_mm: f64,
}

fn projected_axis_point(p: Point, a: Point, b: Point) -> Option<(Point, f64)> {
    let d = [b[0] - a[0], b[1] - a[1]];
    let length2 = d[0] * d[0] + d[1] * d[1];
    if length2 <= 1e-8 {
        return None;
    }
    let t = ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / length2;
    let q = [a[0] + t.clamp(0., 1.) * d[0], a[1] + t.clamp(0., 1.) * d[1]];
    Some((q, (p[0] - q[0]).hypot(p[1] - q[1])))
}

/// Invert the projected vertical plane, not the current floor's XOY plane.
fn vertical_plane_point(
    pointer: Pos2,
    a: Point,
    b: Point,
    z: [f64; 2],
    project: &impl Fn([f64; 3]) -> (Pos2, f64),
) -> Option<(Point, f32, f64)> {
    let origin = project([a[0], a[1], z[0]]);
    let u = project([b[0], b[1], z[0]]).0 - origin.0;
    let v = project([a[0], a[1], z[1]]).0 - origin.0;
    let det = u.x * v.y - u.y * v.x;
    if det.abs() <= 1e-12 || det.abs() < u.length() * v.length() * 1e-4 {
        return None;
    }
    let d = pointer - origin.0;
    let t = ((d.x * v.y - d.y * v.x) / det).clamp(0., 1.) as f64;
    let h = (u.x * d.y - u.y * d.x) / det;
    let point = [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])];
    let closest = project([
        point[0],
        point[1],
        z[0] + h.clamp(0., 1.) as f64 * (z[1] - z[0]),
    ]);
    Some((point, closest.0.distance(pointer), closest.1))
}

impl App {
    pub(super) fn selected_wall(&self) -> Option<u64> {
        let mut ids = self
            .contours
            .iter()
            .filter(|c| self.is_selected(c.id))
            .filter_map(|c| match c.kind {
                Kind::Support => Some(c.id),
                Kind::WallOpening => c.parent,
                _ => None,
            })
            .collect::<std::collections::BTreeSet<_>>();
        if ids.len() != 1 {
            return None;
        }
        let id = ids.pop_first()?;
        self.contours
            .iter()
            .any(|c| c.id == id && c.kind == Kind::Support && self.contour_visible(c))
            .then_some(id)
    }

    pub(super) fn prepare_wall_opening(&mut self) -> bool {
        let Some(id) = self.selected_wall() else {
            self.status = "Сначала выберите одну стену для отверстия.".into();
            return false;
        };
        let wall = self.contours.iter().find(|c| c.id == id).unwrap();
        if wall.straight_edges().is_empty() {
            self.status = "Отверстие можно построить на прямом участке стены.".into();
            return false;
        }
        let z = self.source_heights(wall);
        let height = z.last().copied().unwrap_or(z[0]) - z[0];
        if !height.is_finite() || height <= 1e-4 {
            self.status = "У выбранной стены некорректная высота.".into();
            return false;
        }
        self.wall_opening = State {
            height_mm: 2100f64.min(height),
            ..Default::default()
        };
        self.fe_selection.items.clear();
        true
    }

    pub(super) fn validate_wall_opening_ui(
        &self,
        opening: &Contour,
        all: &[Contour],
    ) -> Result<(), String> {
        wall_openings::validate(opening, all)?;
        let parent = all
            .iter()
            .find(|c| Some(c.id) == opening.parent)
            .ok_or("Стена отверстия отсутствует")?;
        let heights = self.source_heights(parent);
        wall_openings::resolve(opening, parent, [heights[0], *heights.last().unwrap()])?;
        Ok(())
    }

    pub(super) fn wall_opening_click(&mut self, p: Point) {
        if self.kind_editing_blocked(Kind::WallOpening) {
            return;
        }
        if self.draft.is_empty() {
            self.wall_opening.segment = None;
        }
        let Some(wall) = self
            .contours
            .iter()
            .find(|c| Some(c.id) == self.draft_parent && c.kind == Kind::Support)
        else {
            self.status = "Выбранная стена больше не существует.".into();
            return;
        };
        let selected = self
            .wall_opening
            .segment
            .or(self.wall_opening.hover_segment);
        let found = wall
            .straight_edges()
            .into_iter()
            .filter(|(i, _, _)| selected.is_none_or(|s| s == *i))
            .filter_map(|(i, a, b)| projected_axis_point(p, a, b).map(|(q, d)| (i, q, d)))
            .min_by(|a, b| a.2.total_cmp(&b.2));
        let Some((segment, point, _)) = found.filter(|v| v.2 <= 1e-4) else {
            self.status = "Обе точки отверстия должны лежать на одном прямом участке стены.".into();
            return;
        };
        if self
            .draft
            .first()
            .is_some_and(|a| (a[0] - point[0]).hypot(a[1] - point[1]) <= 1e-4)
        {
            self.status = "Укажите вторую точку на ненулевой ширине от первой.".into();
            return;
        }
        self.sketch_snapshot();
        self.wall_opening.segment = Some(segment);
        self.draft.push(point);
        if self.draft.len() == 2 {
            self.finish();
        }
    }

    pub(super) fn wall_opening_plan_target(
        &mut self,
        pointer: Pos2,
        camera: Camera,
        rect: Rect,
    ) -> Option<Point> {
        if self.draft.is_empty() {
            self.wall_opening.segment = None;
        }
        let wall = self
            .contours
            .iter()
            .find(|c| Some(c.id) == self.draft_parent && c.kind == Kind::Support)?;
        let raw = camera.world(pointer, rect);
        let found = wall
            .straight_edges()
            .into_iter()
            .filter(|(i, _, _)| self.wall_opening.segment.is_none_or(|s| s == *i))
            .filter_map(|(i, a, b)| {
                projected_axis_point(raw, a, b)
                    .map(|(q, _)| (i, q, camera.screen(q, rect).distance(pointer)))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))?;
        if self.wall_opening.segment.is_none() && found.2 > 14. {
            self.wall_opening.hover_segment = None;
            return None;
        }
        self.wall_opening.hover_segment = Some(found.0);
        Some(self.wall_opening_snap(found.1, found.0, |p| camera.screen(p, rect)))
    }

    fn wall_opening_snap(
        &self,
        point: Point,
        segment: usize,
        screen: impl Fn(Point) -> Pos2,
    ) -> Point {
        if !self.snap_settings.geometry_nodes {
            return point;
        }
        let Some(wall) = self
            .contours
            .iter()
            .find(|c| Some(c.id) == self.draft_parent)
        else {
            return point;
        };
        let Some((_, a, b)) = wall
            .straight_edges()
            .into_iter()
            .find(|(i, _, _)| *i == segment)
        else {
            return point;
        };
        let candidates = [a, b].into_iter().chain(
            self.contours
                .iter()
                .filter(|c| {
                    c.kind == Kind::WallOpening
                        && c.parent == self.draft_parent
                        && self.contour_visible(c)
                })
                .flat_map(|c| c.points.iter().copied()),
        );
        candidates
            .filter(|q| projected_axis_point(*q, a, b).is_some_and(|(_, d)| d <= 1e-4))
            .map(|q| (q, screen(q).distance(screen(point))))
            .filter(|(_, d)| *d <= 10.)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(point, |v| v.0)
    }

    pub(super) fn wall_opening_button(&self, ui: &mut egui::Ui, enabled: bool) -> egui::Response {
        let response = ui.add_enabled(
            enabled,
            egui::Button::new("")
                .min_size(Vec2::splat(ICON_BUTTON_SIZE))
                .selected(self.mode == Some(Kind::WallOpening)),
        );
        let painter = ui.painter().with_clip_rect(response.rect);
        let at = |x, y| response.rect.center() + egui::vec2(x, y) * 0.82;
        let ink = if enabled {
            Color32::from_rgb(87, 180, 236)
        } else {
            ui.visuals().weak_text_color()
        };
        let hole = if enabled {
            Color32::from_rgb(255, 165, 90)
        } else {
            ink
        };
        let outer = [at(-15., 11.), at(15., 5.), at(15., -13.), at(-15., -7.)];
        painter.add(egui::Shape::convex_polygon(
            outer.to_vec(),
            ink.gamma_multiply(0.18),
            Stroke::new(1.6, ink),
        ));
        let inner = [at(-6., 6.), at(6., 3.5), at(6., -5.), at(-6., -2.5)];
        painter.add(egui::Shape::convex_polygon(
            inner.to_vec(),
            ui.visuals().panel_fill,
            Stroke::new(1.8, hole),
        ));
        response
    }

    pub(super) fn spatial_wall_opening(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        rect: Rect,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        projected: &[(Pos2, f64)],
    ) -> bool {
        self.dynamic_rect = None;
        if self.draft.is_empty() {
            self.wall_opening.segment = None;
        }
        let Some(wall) = self
            .contours
            .iter()
            .find(|c| Some(c.id) == self.draft_parent && c.kind == Kind::Support)
        else {
            return true;
        };
        let heights = self.source_heights(wall);
        let z = [heights[0], *heights.last().unwrap()];
        let edges = wall.straight_edges();
        let pointer = response
            .hover_pos()
            .filter(|p| !self.toolbar_rect.is_some_and(|r| r.contains(*p)));
        let target = pointer.and_then(|pointer| {
            edges
                .iter()
                .filter(|(i, _, _)| self.wall_opening.segment.is_none_or(|s| s == *i))
                .filter_map(|&(i, a, b)| {
                    vertical_plane_point(pointer, a, b, z, project)
                        .map(|(q, d, depth)| (i, q, d, depth))
                })
                .filter(|(_, _, d, _)| self.wall_opening.segment.is_some() || *d <= 14.)
                .min_by(|a, b| a.2.total_cmp(&b.2).then_with(|| b.3.total_cmp(&a.3)))
        });
        let target = target.map(|(i, q, _, _)| {
            self.wall_opening.hover_segment = Some(i);
            self.wall_opening_snap(q, i, |p| project([p[0], p[1], z[0]]).0)
        });
        if target.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        }
        if !edges
            .iter()
            .any(|&(_, a, b)| vertical_plane_point(rect.center(), a, b, z, project).is_some())
        {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Для построения отверстия поверните вид к плоскости выбранной стены",
                egui::FontId::proportional(14.),
                Color32::LIGHT_BLUE,
            );
        }
        let mut builder = spatial_depth::Builder::new(rect, projected);
        let ink = self.contour_color(Kind::WallOpening);
        if let Some(target) = target {
            let top = z[0] + self.wall_opening.height_mm;
            let ends = [self.draft.first().copied().unwrap_or(target), target];
            let face = [
                [ends[0][0], ends[0][1], z[0]],
                [ends[1][0], ends[1][1], z[0]],
                [ends[1][0], ends[1][1], top],
                [ends[0][0], ends[0][1], top],
            ];
            for i in 0..4 {
                builder.line([project(face[i]), project(face[(i + 1) % 4])], 2.2, ink);
            }
            for p in face {
                let p = project(p).0;
                ui.painter().circle_filled(p, 3., ink);
            }
        }
        spatial_depth::paint_layer(
            ui.painter(),
            rect,
            std::sync::Arc::new(builder.vertices),
            spatial_depth::Layer::Construction,
        );
        if response.clicked_by(egui::PointerButton::Primary) {
            if let Some(point) = target {
                self.wall_opening_click(point);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wall_app() -> App {
        let mut app = App::new_project();
        app.begin(Kind::Support);
        app.sketch_click([0., 0.], false);
        app.sketch_click([6000., 0.], false);
        app.finish();
        app
    }

    #[test]
    fn wall_opening_two_points_parent_default_height_and_undo() {
        let mut app = wall_app();
        let parent = app.selected.unwrap();
        app.contours[0].placement.top.offset_mm = -2000.;
        let before = app.contours.clone();
        app.begin(Kind::WallOpening);
        assert_eq!(app.draft_parent, Some(parent));
        assert!(!app.can_choose_tool(Tool::Rectangle));
        app.sketch_click([1200., 0.], false);
        app.sketch_click([2400., 0.], false);
        assert_eq!(app.contours.len(), 2, "{}", app.status);
        let opening = &app.contours[1];
        assert_eq!(opening.kind, Kind::WallOpening);
        assert_eq!(opening.parent, Some(parent));
        assert_eq!(opening.placement.wall_opening_height_mm, 1000.);
        assert!(app.properties.open);
        assert_eq!(app.operation_sources().len(), 1);
        app.undo();
        assert_eq!(app.contours, before);
    }

    #[test]
    fn wall_opening_picks_vertical_plane_when_floor_is_edge_on() {
        let project = |p: [f64; 3]| {
            (
                Pos2::new((p[0] * 0.1) as f32, (300. - p[2] * 0.1) as f32),
                0.,
            )
        };
        let point = vertical_plane_point(
            Pos2::new(175., 190.),
            [0., 0.],
            [6000., 0.],
            [0., 3000.],
            &project,
        )
        .unwrap();
        assert!((point.0[0] - 1750.).abs() < 0.001 && point.0[1].abs() < 1e-8);
        assert!(point.1 < 1e-4);
        assert!(
            vertical_plane_point(Pos2::ZERO, [0., 0.], [0., 6000.], [0., 3000.], &project)
                .is_none()
        );
        let mut app = wall_app();
        app.begin(Kind::WallOpening);
        app.sketch_click([1000., 0.], false);
        app.sketch_click([2000., 100.], false);
        assert_eq!(app.draft.len(), 1);
        assert_eq!(app.contours.len(), 1);
        app.set_kind_lock(Kind::Hole, true);
        app.sketch_click([2000., 0.], false);
        assert_eq!(app.contours.len(), 1);
    }

    #[test]
    fn wall_opening_properties_validate_actual_height_and_undo_as_one_edit() {
        let mut app = wall_app();
        app.begin(Kind::WallOpening);
        app.sketch_click([1000., 0.], false);
        app.sketch_click([2500., 0.], false);
        let id = app.selected.unwrap();
        let items = [object_properties::Item::Contour(id)];
        let history = app.history.len();
        let widget = egui::Id::unique("wall_opening_bottom");
        app.property_apply(
            &items,
            object_properties::Change::WallOpeningBottom(300.),
            widget,
        );
        app.property_apply(
            &items,
            object_properties::Change::WallOpeningBottom(600.),
            widget,
        );
        assert_eq!(app.history.len(), history + 1);
        assert_eq!(app.source_heights(&app.contours[1]), [600., 2700.]);
        app.property_apply(
            &items,
            object_properties::Change::WallOpeningBottom(3500.),
            widget,
        );
        assert_eq!(app.contours[1].placement.wall_opening_bottom_mm, 600.);
        assert_eq!(app.history.len(), history + 1);
        app.undo();
        assert_eq!(app.contours[1].placement.wall_opening_bottom_mm, 0.);
        app.property_apply(
            &items,
            object_properties::Change::MovementLock(true),
            egui::Id::unique("lock"),
        );
        app.property_apply(
            &items,
            object_properties::Change::WallOpeningHeight(1200.),
            egui::Id::unique("height"),
        );
        assert_eq!(app.contours[1].placement.wall_opening_height_mm, 2100.);
        app.undo();
        app.property_apply(
            &items,
            object_properties::Change::WallOpeningBottom(-500.),
            widget,
        );
        assert_eq!(app.source_heights(&app.contours[1]), [0., 1600.]);
    }

    #[test]
    fn wall_opening_uses_own_selection_bit_and_shared_hole_flags() {
        let mut app = wall_app();
        let parent = app.selected.unwrap();
        app.begin(Kind::WallOpening);
        app.sketch_click([1000., 0.], false);
        app.sketch_click([2500., 0.], false);
        let opening = app.contours[1].clone();
        assert!(app.selectable(&opening));
        app.selection_filter[14] = false;
        assert!(!app.selectable(&opening));
        app.selection_filter[14] = true;
        app.view_visibility.contours.insert(parent);
        assert!(!app.selectable(&opening));
        app.view_visibility.contours.clear();
        app.drawing_visibility.contours[1] = false;
        assert!(!app.contour_visible(&opening));
        app.drawing_visibility.contours[1] = true;
        app.set_kind_lock(Kind::Hole, true);
        assert!(!app.contour_editable(opening.id));
        app.set_kind_lock(Kind::Hole, false);
        app.contours[1].placement.movement_locked = true;
        app.schema_analysis.mode = Some(schema_analysis::Mode::MovementLocks);
        app.schema_refresh();
        assert_eq!(
            app.schema_hover(opening.id).as_deref(),
            Some("Перемещение: Заблокировано")
        );
    }
}
