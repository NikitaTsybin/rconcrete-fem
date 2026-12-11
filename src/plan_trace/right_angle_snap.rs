use super::super::*;
use glam::{DVec2, DVec3};

const SNAP_PIXELS: f32 = 8.;
const MIN_LEG: f64 = 1e-6;

fn neighbor_indices(vertex: usize, count: usize, closed: bool) -> Option<[usize; 2]> {
    if count < 3 || vertex >= count || !closed && (vertex == 0 || vertex + 1 == count) {
        return None;
    }
    Some([(vertex + count - 1) % count, (vertex + 1) % count])
}

fn corner(drag: &VertexDrag) -> Option<[Point; 2]> {
    let vertex = drag.vertex?;
    let source = &drag.original;
    if source.grid.is_some() {
        return None;
    }
    if source.curves.is_empty() {
        return neighbor_indices(vertex, source.points.len(), source.closed())
            .map(|ends| ends.map(|i| source.points[i]));
    }
    let point = *source.handles().get(vertex)?;
    let edges = source.straight_edges();
    let incoming = edges.iter().find(|(_, _, b)| *b == point)?;
    let outgoing = edges.iter().find(|(_, a, _)| *a == point)?;
    Some([incoming.1, outgoing.2])
}

// A right angle at Q lies on the sphere with the two fixed points as diameter.
// Its intersection with the plane in which the vertex can move is a circle.
fn on_plane(raw: DVec3, a: DVec3, b: DVec3, normal: DVec3) -> Option<DVec3> {
    let center = a + (b - a) * 0.5;
    let lift = (raw - center).dot(normal);
    let center_in_plane = center + lift * normal;
    let radius_squared = a.distance_squared(b) * 0.25 - lift * lift;
    if radius_squared <= MIN_LEG * MIN_LEG || !radius_squared.is_finite() {
        return None;
    }
    let radial = (raw - center_in_plane).try_normalize()?;
    let target = center_in_plane + radial * radius_squared.sqrt();
    (target.distance(a).min(target.distance(b)) > MIN_LEG).then_some(target)
}

fn in_plan(raw: Point, [a, b]: [Point; 2]) -> Option<Point> {
    let spatial = |[x, y]: Point| DVec3::new(x, y, 0.);
    let q = on_plane(spatial(raw), spatial(a), spatial(b), DVec3::Z)?;
    Some([q.x, q.y])
}

// In a vertical editing view a planar object's XY vertex moves along a line.
fn on_line(raw: DVec2, anchor: DVec2, axis: DVec2, [a, b]: [Point; 2]) -> Option<DVec2> {
    let a = DVec2::from_array(a);
    let b = DVec2::from_array(b);
    let center = a + (b - a) * 0.5;
    let foot = anchor + axis * (center - anchor).dot(axis);
    let radius_squared = a.distance_squared(b) * 0.25 - center.distance_squared(foot);
    if radius_squared < 0. || !radius_squared.is_finite() {
        return None;
    }
    let offset = axis * radius_squared.sqrt();
    [foot - offset, foot + offset]
        .into_iter()
        .filter(|p| p.distance(a).min(p.distance(b)) > MIN_LEG)
        .min_by(|p, q| {
            raw.distance_squared(*p)
                .total_cmp(&raw.distance_squared(*q))
        })
}

impl App {
    fn free_beam_corner(&self, drag: &VertexDrag) -> Option<(DVec3, [DVec3; 2])> {
        let beam = self.source_beam_path(&drag.original);
        let vertex = drag.vertex?;
        let ends = neighbor_indices(vertex, beam.len(), false)?;
        Some((
            DVec3::from_array(beam[vertex]),
            ends.map(|i| DVec3::from_array(beam[i])),
        ))
    }

    pub(in crate::plan_trace::app) fn right_angle_snap(
        &self,
        raw: Point,
        pointer: Pos2,
        project: impl Fn(Point) -> Pos2,
    ) -> Option<snap::Snap> {
        let drag = self
            .drag
            .as_ref()
            .filter(|_| self.snap_settings.right_angle)?;
        let point = if drag.original.is_free_beam() {
            let (vertex, [a, b]) = self.free_beam_corner(drag)?;
            let q = on_plane(DVec3::new(raw[0], raw[1], vertex.z), a, b, DVec3::Z)?;
            [q.x, q.y]
        } else {
            in_plan(raw, corner(drag)?)?
        };
        (project(point).distance(pointer) <= SNAP_PIXELS).then_some(snap::Snap {
            point,
            kind: snap::Kind::RightAngle,
        })
    }

    pub(in crate::plan_trace::app) fn right_angle_on_view(
        &self,
        raw: [f64; 3],
        pointer: Pos2,
        normal: DVec3,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
    ) -> Option<[f64; 3]> {
        let drag = self
            .drag
            .as_ref()
            .filter(|_| self.snap_settings.right_angle)?;
        let target = if drag.original.is_free_beam() {
            let (_, [a, b]) = self.free_beam_corner(drag)?;
            on_plane(DVec3::from_array(raw), a, b, normal)?.to_array()
        } else {
            let [x, y, z] = raw;
            let ends = corner(drag)?;
            let [x, y] = if normal.z.abs() > 0.5 {
                in_plan([x, y], ends)?
            } else {
                let axis = DVec2::new(-normal.y, normal.x).try_normalize()?;
                on_line(DVec2::new(x, y), DVec2::from_array(drag.anchor), axis, ends)?.to_array()
            };
            [x, y, z]
        };
        (project(target).0.distance(pointer) <= SNAP_PIXELS).then_some(target)
    }
}

pub(in crate::plan_trace::app) fn marker(painter: &egui::Painter, at: Pos2) {
    let ink = Color32::from_rgb(255, 204, 90);
    painter.rect_stroke(
        Rect::from_center_size(at, Vec2::splat(10.)),
        0.,
        Stroke::new(1.8_f32, ink),
        egui::StrokeKind::Middle,
    );
    painter.text(
        at + egui::vec2(9., -7.),
        egui::Align2::LEFT_BOTTOM,
        "90°",
        egui::FontId::proportional(13.),
        ink,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn right_angle_projection_respects_plan_and_spatial_editing_planes() {
        let a = [0., 0.];
        let b = [2000., 0.];
        assert_eq!(in_plan([1000., 990.], [a, b]), Some([1000., 1000.]));
        assert!(in_plan([1000., 0.], [a, b]).is_none());
        assert!(in_plan(a, [a, b]).is_none());
        let p = on_line(
            DVec2::new(1798., 600.),
            DVec2::new(0., 600.),
            DVec2::X,
            [a, b],
        )
        .unwrap();
        assert!((p.x - 1800.).abs() < 1e-10);
        let [a, b] = [DVec3::new(0., 0., 0.), DVec3::new(0., 0., 2000.)];
        let q = on_plane(DVec3::new(990., 0., 1000.), a, b, DVec3::Z).unwrap();
        assert!((a - q).dot(b - q).abs() < 1e-9);
        assert_eq!(q.z, 1000.);
        assert_eq!(neighbor_indices(0, 4, true), Some([3, 1]));
        assert!(neighbor_indices(0, 4, false).is_none());
    }

    #[test]
    fn right_angle_is_an_independent_vertex_snap_with_screen_tolerance() {
        let mut app = App::default();
        let original: Contour = serde_json::from_value(serde_json::json!({
            "id": 1, "kind": "Auxiliary", "points": [[0., 0.], [1000., 750.], [2000., 0.]],
            "parent": null, "support_open": true, "load": null, "refinement": null,
            "curves": []
        }))
        .unwrap();
        app.drag = Some(VertexDrag {
            id: 1,
            vertex: Some(1),
            edge: None,
            anchor: [1000., 750.],
            before: vec![],
            original,
        });
        let project = |p: Point| egui::pos2(p[0] as f32 * 0.1, p[1] as f32 * 0.1);
        let nearby = [1000., 990.];
        assert!(app
            .right_angle_snap(nearby, project(nearby), project)
            .is_none());
        app.snap_settings.right_angle = true;
        assert!(!app.snap_settings.polar);
        let snap = app
            .right_angle_snap(nearby, project(nearby), project)
            .unwrap();
        assert_eq!(snap.point, [1000., 1000.]);
        assert_eq!(snap.kind, snap::Kind::RightAngle);
        let far = [1000., 850.];
        assert!(app.right_angle_snap(far, project(far), project).is_none());
        app.drag.as_mut().unwrap().vertex = Some(0);
        assert!(app
            .right_angle_snap(nearby, project(nearby), project)
            .is_none());
    }
}
