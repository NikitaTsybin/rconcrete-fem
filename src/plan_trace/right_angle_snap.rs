use super::super::*;
use glam::DVec3;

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

// Only the other two corners of the axis-aligned rectangle are valid.
fn axis_corners([[ax, ay], [bx, by]]: [Point; 2]) -> Option<[Point; 2]> {
    let dx = (bx - ax).abs();
    let dy = (by - ay).abs();
    (dx.is_finite() && dy.is_finite() && dx > MIN_LEG && dy > MIN_LEG)
        .then_some([[ax, by], [bx, ay]])
}

fn beam_corners(vertex: DVec3, ends: [DVec3; 2], normal: DVec3) -> Option<[DVec3; 2]> {
    let u = DVec3::Z.cross(normal).try_normalize().unwrap_or(DVec3::X);
    let v = normal.cross(u);
    let [a, b] = ends.map(|p| p - vertex);
    // Perpendicular projections alone do not guarantee a right angle in 3D.
    if a.dot(normal).abs().min(b.dot(normal).abs()) > MIN_LEG {
        return None;
    }
    let points = [a, b].map(|p| [p.dot(u), p.dot(v)]);
    Some(axis_corners(points)?.map(|[x, y]| vertex + u * x + v * y))
}

fn nearest<T: Copy>(
    targets: impl IntoIterator<Item = T>,
    pointer: Pos2,
    project: impl Fn(T) -> Pos2,
) -> Option<T> {
    targets
        .into_iter()
        .map(|p| (p, project(p).distance(pointer)))
        .filter(|(_, distance)| *distance <= SNAP_PIXELS)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(p, _)| p)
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
        pointer: Pos2,
        project: impl Fn(Point) -> Pos2,
    ) -> Option<snap::Snap> {
        let drag = self
            .drag
            .as_ref()
            .filter(|_| self.snap_settings.right_angle)?;
        let targets = if drag.original.is_free_beam() {
            let (vertex, ends) = self.free_beam_corner(drag)?;
            beam_corners(vertex, ends, DVec3::Z)?.map(|q| [q.x, q.y])
        } else {
            axis_corners(corner(drag)?)?
        };
        Some(snap::Snap {
            point: nearest(targets, pointer, project)?,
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
        if drag.original.is_free_beam() {
            let (vertex, ends) = self.free_beam_corner(drag)?;
            let targets = beam_corners(vertex, ends, normal)?.map(|p| p.to_array());
            return nearest(targets, pointer, |p| project(p).0);
        }
        // A vertical view locks the depth of a planar object's XY vertex.
        let [ax, ay] = drag.anchor;
        let targets = axis_corners(corner(drag)?)?
            .into_iter()
            .filter(|&[x, y]| ((x - ax) * normal.x + (y - ay) * normal.y).abs() <= MIN_LEG)
            .map(|[x, y]| [x, y, raw[2]]);
        nearest(targets, pointer, |p| project(p).0)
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
    fn right_angle_requires_two_nonzero_legs_in_the_editing_plane() {
        assert!(axis_corners([[0., 0.], [2000., 0.]]).is_none());
        assert!(axis_corners([[0., 0.], [0., 2000.]]).is_none());
        let ends = [DVec3::new(10., 50., 20.), DVec3::new(210., 50., 320.)];
        let vertex = DVec3::new(90., 50., 130.);
        assert_eq!(
            beam_corners(vertex, ends, DVec3::Y).unwrap(),
            [DVec3::new(10., 50., 320.), DVec3::new(210., 50., 20.)]
        );
        assert!(beam_corners(vertex + DVec3::Y, ends, DVec3::Y).is_none());
        assert_eq!(neighbor_indices(0, 4, true), Some([3, 1]));
        assert!(neighbor_indices(0, 4, false).is_none());
    }

    #[test]
    fn right_angle_is_an_independent_vertex_snap_with_screen_tolerance() {
        let mut app = App::default();
        let original: Contour = serde_json::from_value(serde_json::json!({
            "id": 1, "kind": "Auxiliary", "points": [[0., 0.], [1000., 750.], [2000., 1000.]],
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
        let nearby = project([10., 990.]);
        assert!(app.right_angle_snap(nearby, project).is_none());
        app.snap_settings.right_angle = true;
        assert!(!app.snap_settings.polar);
        let snap = app.right_angle_snap(nearby, project).unwrap();
        assert_eq!(snap.point, [0., 1000.]);
        assert_eq!(snap.kind, snap::Kind::RightAngle);
        let other = app.right_angle_snap(project([1920., 0.]), project).unwrap();
        assert_eq!(other.point, [2000., 0.]);
        assert!(app.right_angle_snap(project([1910., 0.]), project).is_none());
        // A 90° angle with two tilted legs used to snap to the diameter circle.
        assert!(app.right_angle_snap(project([1500., -500.]), project).is_none());
        app.drag.as_mut().unwrap().vertex = Some(0);
        assert!(app.right_angle_snap(nearby, project).is_none());
    }
}
