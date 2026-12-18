//! Work in page-local coordinates until the cursor query. Moving or scaling
//! a sheet must not invalidate the PDF worker's spatial index.
use super::*;
use crate::plan_trace::underlay::{Data, Underlay};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan_trace::pdf_vector;

    #[test]
    fn pdf_snap_respects_transform_view_and_switches() {
        let bytes =
            pdf_vector::tests::document("20 30 m 180 30 l S 60 10 m 60 90 l S", "", "", vec![]);
        let mesh = pdf_vector::extract(bytes.clone(), 1).unwrap();
        let u = Underlay {
            id: 37,
            name: "sheet".into(),
            visible: true,
            transparency: 0.,
            scale: 2.,
            scale_y: Some(3.),
            angle_rad: 0.4,
            origin: [300., 500.],
            data: Data::Pdf {
                width: 2,
                height: 1,
                rgba: vec![255; 8],
                size_mm: [200., 100.],
                source: Some(std::sync::Arc::new(bytes)),
                page: 1,
            },
        };
        let mut app = App::new_project();
        app.building.enabled = true;
        app.building.floors[0].elevation_mm = 1200.;
        app.camera.zoom = 1.;
        app.show_dxf = true;
        app.vector_pdf = true;
        app.snap_settings.geometry_nodes = true;
        app.snap_settings.nearest = false;
        app.snap_settings.grid_nodes = false;
        app.snap_settings.midpoint = false;
        let point = |x, y| u.point([x, y]);
        app.underlays.push(u.clone());
        app.sync_underlays();
        app.pdf_vectors.borrow_mut().insert_test_page(&u, mesh);
        let hit = |app: &App, x, y| app.snap(point(x, y), None).map(|s| s.point);
        let check = |p: Point, expected: Point| {
            assert!((p[0] - expected[0]).hypot(p[1] - expected[1]) < 0.001)
        };
        check(hit(&app, 21., 31.).unwrap(), point(20., 30.));
        check(hit(&app, 61., 31.).unwrap(), point(60., 30.));
        assert!(hit(&app, 101., 31.).is_none());
        app.snap_settings.geometry_nodes = false;
        app.snap_settings.midpoint = true;
        check(hit(&app, 101., 31.).unwrap(), point(100., 30.));
        app.snap_settings.midpoint = false;
        app.snap_settings.nearest = true;
        check(hit(&app, 130., 31.).unwrap(), point(130., 30.));
        app.vector_pdf = false;
        assert!(hit(&app, 130., 31.).is_none());
        app.vector_pdf = true;
        app.spatial.enabled = true;
        app.snap_settings.geometry_nodes = true;
        let project = |[x, y, z]: [f64; 3]| (egui::pos2(x as f32, y as f32), z);
        let [x, y] = point(61., 31.);
        let pointer = project([x, y, 0.]).0;
        let rect = Rect::from_center_size(pointer, Vec2::splat(600.));
        let spatial = |app: &App| app.spatial_vertex_snap(pointer, &project, &[], rect, None);
        let [sx, sy, sz] = spatial(&app).unwrap().1;
        check([sx, sy], point(60., 30.));
        assert_eq!(sz, 1200.);
        app.underlays[0].visible = false;
        assert!(spatial(&app).is_none());
    }
}

type Edge = [Point; 2];

// Dense hatches in a zoomed-out drawing must not start a quadratic search
// across thousands of lines. Limit only the intersection pairs.
const INTERSECTION_LINES: usize = 128;

fn distance(p: Point, [a, b]: Edge) -> f64 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let t = (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1])
        / (d[0] * d[0] + d[1] * d[1]).max(1e-24))
    .clamp(0., 1.);
    (a[0] + t * d[0] - p[0]).hypot(a[1] + t * d[1] - p[1])
}

pub(super) fn for_intersections(edges: &mut [Edge], p: Point) -> &[Edge] {
    if edges.len() <= INTERSECTION_LINES {
        return edges;
    }
    let (near, _, _) = edges.select_nth_unstable_by(INTERSECTION_LINES, |a, b| {
        distance(p, *a).total_cmp(&distance(p, *b))
    });
    near
}

impl App {
    fn pdf_edges_at(&self, u: &Underlay, p: Point, radius: f64, mut emit: impl FnMut(Edge)) {
        let Data::Pdf { size_mm, .. } = &u.data else {
            return;
        };
        if !u.visible
            || u.transparency >= 1.
            || self.skip_underlay_transform_snap(u.id)
            || self
                .underlay_drag
                .as_ref()
                .is_some_and(|d| d.before.id == u.id)
            || !radius.is_finite()
            || !p.iter().all(|v| v.is_finite())
        {
            return;
        }
        let cache = self.pdf_vectors.borrow();
        let Some(mesh) = cache.ready(u) else { return };
        let t = u.transform();
        let local = t.inverse(p);
        let reach = radius / t.scale[0].min(t.scale[1]);
        mesh.snap_lines.visit(*size_mm, local, reach, |e| {
            let edge = e.map(|q| t.point(q));
            if distance(p, edge) <= radius {
                emit(edge);
            }
        });
    }

    pub(super) fn plan_pdf_edges(&self, p: Point, radius: f64) -> Vec<Edge> {
        let mut edges = Vec::new();
        let modes = self.snap_settings;
        if self.show_dxf
            && self.vector_pdf
            && (modes.geometry_nodes || modes.midpoint || modes.nearest)
        {
            for u in &self.underlays {
                if matches!(u.data, Data::Pdf { .. })
                    && self.floor_underlay_visible(u.id)
                    && self.underlay_view_frame(u.id).is_none()
                {
                    self.pdf_edges_at(u, p, radius, |e| edges.push(e));
                }
            }
        }
        edges
    }

    pub(super) fn spatial_pdf_edges(
        &self,
        pointer: Pos2,
        rect: Rect,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        exclude: Option<u64>,
        mut visit: impl FnMut(editing_views::Frame, Point, Vec<Edge>),
    ) {
        if !self.show_dxf || !self.vector_pdf {
            return;
        }
        for u in &self.underlays {
            if !matches!(u.data, Data::Pdf { .. })
                || Some(u.id) == exclude
                || self.underlay_hidden(u.id)
            {
                continue;
            }
            let frame = self.underlay_frame(u.id);
            let Some(camera) = frame.camera(project) else {
                continue;
            };
            let p = camera.world(pointer, rect);
            let radius = [egui::vec2(12., 0.), egui::vec2(0., 12.)]
                .into_iter()
                .map(|v| {
                    let q = camera.world(pointer + v, rect);
                    (q[0] - p[0]).hypot(q[1] - p[1])
                })
                .sum();
            let mut edges = Vec::new();
            self.pdf_edges_at(u, p, radius, |e| edges.push(e));
            if !edges.is_empty() {
                visit(frame, p, edges);
            }
        }
    }

    pub(super) fn spatial_pdf_nodes(
        &self,
        pointer: Pos2,
        rect: Rect,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        exclude: Option<u64>,
        mut emit: impl FnMut([f64; 3]),
    ) {
        self.spatial_pdf_edges(pointer, rect, project, exclude, |frame, p, mut edges| {
            for &[a, b] in &edges {
                if self.snap_settings.geometry_nodes {
                    emit(frame.point(a));
                    if a != b {
                        emit(frame.point(b));
                    }
                }
                if self.snap_settings.midpoint && a != b {
                    emit(frame.point([(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]));
                }
            }
            if !self.snap_settings.geometry_nodes {
                return;
            }
            // Test intersections in one page plane only. Projected crossings
            // between storeys are not spatial nodes.
            edges.retain(|[a, b]| a != b);
            let lines = for_intersections(&mut edges, p);
            for (i, &[a, b]) in lines.iter().enumerate() {
                let direction = [b[0] - a[0], b[1] - a[1]];
                let k = usize::from(direction[1].abs() > direction[0].abs());
                for &other in &lines[i + 1..] {
                    if let Some(q) = snap::axis_intersection(a, direction, other) {
                        let t = (q[k] - a[k]) / direction[k];
                        if (0. ..=1.).contains(&t) {
                            emit(frame.point(q));
                        }
                    }
                }
            }
        });
    }
}
