use super::*;

const EDGE_PICK_PX: f32 = 10.;

impl App {
    pub(super) fn spatial_measurement_target(
        &mut self,
        ui: &egui::Ui,
        rect: Rect,
        pointer: Pos2,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        projected: &[(Pos2, f64)],
        occlusion: Option<&spatial_results::Occlusion>,
    ) -> Option<[f64; 3]> {
        let vertex = self
            .spatial_vertex_snap(pointer, project, projected, rect, None)
            .map(|s| s.1);
        let geometry = vertex.or_else(|| {
            self.snap_settings
                .nearest
                .then(|| self.spatial_measurement_edge(pointer, rect, project, occlusion))
                .flatten()
        });
        let first = self.measurements.spatial_draft.first().copied();
        let origin = first.unwrap_or([0., 0., self.measurement_floor_z()]);
        let view = self.editing_view_frame();
        let mut frame = view.unwrap_or_else(|| {
            let normal = first
                .and_then(|_| self.measurements.locks.normal())
                .unwrap_or(2);
            let basis = |axis| std::array::from_fn(|i| if i == axis { 1. } else { 0. });
            editing_views::Frame {
                u: basis((normal + 1) % 3),
                v: basis((normal + 2) % 3),
                n: basis(normal),
                origin,
            }
        });
        if first.is_some() {
            frame.origin = origin;
        }
        let Some(camera) = frame.camera(project) else {
            return geometry;
        };
        let raw = camera.world(pointer, rect);
        if first.is_none() {
            self.dwell_polar_anchor = None;
            self.dwell_polar_candidate = None;
        } else {
            self.track_polar_node(ui, rect, camera, vertex.map(|p| frame.coords(p)));
            if self.snap_settings.polar {
                let anchors = std::iter::once([0.; 2])
                    .chain(self.dwell_polar_anchor.filter(|a| *a != [0.; 2]));
                let polar = geometry
                    .is_none()
                    .then(|| self.snap_to_polar_rays(raw, camera, anchors.clone()))
                    .flatten()
                    .filter(|s| camera.screen(s.point, rect).distance(pointer) <= EDGE_PICK_PX);
                let painter = ui.painter().with_clip_rect(rect);
                for anchor in anchors {
                    self.draw_polar_guides_at(&painter, rect, camera, raw, polar.is_some(), anchor);
                }
                if let Some(snap) = polar {
                    return Some(frame.point(snap.point));
                }
            }
        }
        geometry.or_else(|| {
            if view.is_some() {
                return raw.iter().all(|v| v.is_finite()).then(|| frame.point(raw));
            }
            if let Some(first) = first.filter(|_| self.measurements.locks.normal().is_some()) {
                return self
                    .measurements
                    .locks
                    .world_on_plane(first, pointer, project);
            }
            let z = self.measurement_floor_z();
            let p = spatial_edit::plane_camera(project, z)?.world(pointer, rect);
            Some([p[0], p[1], z])
        })
    }

    fn spatial_measurement_edge(
        &self,
        pointer: Pos2,
        rect: Rect,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        occlusion: Option<&spatial_results::Occlusion>,
    ) -> Option<[f64; 3]> {
        let mut best: Option<(f32, f64, [f64; 3])> = None;
        let mut consider = |edge: [[f64; 3]; 2]| {
            let at = |t| std::array::from_fn(|i| edge[0][i] + t * (edge[1][i] - edge[0][i]));
            let [lo, hi] = if edge.into_iter().all(|p| self.sections.contains(p)) {
                [0., 1.]
            } else if let Some(interval) = self.sections.segment_interval(edge) {
                interval
            } else {
                return;
            };
            let a = project(at(lo)).0;
            let b = project(at(hi)).0;
            let d = b - a;
            let length2 = d.length_sq();
            if length2 <= 1e-8 || !length2.is_finite() {
                return;
            }
            let t = ((pointer - a).dot(d) / length2).clamp(0., 1.);
            let distance = pointer.distance(a + d * t);
            if distance > EDGE_PICK_PX || best.is_some_and(|value| distance > value.0) {
                return;
            }
            let world = at(lo + f64::from(t) * (hi - lo));
            let (screen, depth) = project(world);
            if best.is_none_or(|value| distance < value.0 || depth > value.1)
                && occlusion.is_none_or(|o| o.visible(screen, depth))
            {
                best = Some((distance, depth, world));
            }
        };
        for c in self.contours.iter().filter(|c| self.contour_visible(c)) {
            match c.kind {
                Kind::Beam => self
                    .source_beam_path(c)
                    .windows(2)
                    .for_each(|p| consider([p[0], p[1]])),
                Kind::Support => {
                    if let Ok(wall) = self.wall_geometry(c) {
                        for patch in &wall.patches {
                            polygon_edges(&patch.corners()).for_each(&mut consider);
                        }
                    }
                }
                Kind::WallOpening => {
                    if let Ok(face) = self.wall_opening_face(c) {
                        polygon_edges(&face).for_each(&mut consider);
                    }
                }
                Kind::Column => {
                    if let Some(&p) = c.points.first().filter(|_| self.drawing_visibility.columns) {
                        let levels = self.source_heights(c);
                        consider([[p[0], p[1], levels[0]], [p[0], p[1], levels[1]]]);
                    }
                }
                _ => {
                    let path = axes::display_path(c);
                    for z in self.source_heights(c) {
                        let lift = |p: Point| [p[0], p[1], z];
                        let count = if c.closed() {
                            path.len()
                        } else {
                            path.len().saturating_sub(1)
                        };
                        polygon_edges(&path)
                            .take(count)
                            .for_each(|edge| consider(edge.map(lift)));
                    }
                }
            }
        }
        if self.show_mesh && self.fe_mesh.is_some() {
            if let Some((_, _, _, _, scene)) = &self.spatial.cache {
                let visible = self.spatial_draw_list(scene);
                for &i in &visible.surfaces {
                    polygon_edges(&scene.surfaces[i].nodes)
                        .for_each(|edge| consider(edge.map(|n| scene.xyz[n])));
                }
                for &i in &visible.beams {
                    consider(scene.beams[i].nodes.map(|n| scene.xyz[n]));
                }
            }
        }
        if self.show_dxf {
            for u in self
                .underlays
                .iter()
                .filter(|u| u.visible && u.transparency < 1. && !self.underlay_hidden(u.id))
            {
                let frame = self.underlay_frame(u.id);
                let Some(camera) = frame.camera(project) else {
                    continue;
                };
                let transform = u.transform();
                let local = |screen| transform.inverse(camera.world(screen, rect));
                let center = local(pointer);
                let radius = [egui::vec2(EDGE_PICK_PX, 0.), egui::vec2(0., EDGE_PICK_PX)]
                    .into_iter()
                    .map(|d| {
                        let p = local(pointer + d);
                        (p[0] - center[0]).hypot(p[1] - center[1])
                    })
                    .sum::<f64>();
                if radius.is_finite() && center.iter().all(|v| v.is_finite()) {
                    self.nearby_cad_edges(u, center, radius, |edge| {
                        consider(edge.map(|p| frame.point(u.point(p))))
                    });
                }
            }
        }
        best.map(|(_, _, p)| p)
    }
}

fn polygon_edges<T: Copy>(points: &[T]) -> impl Iterator<Item = [T; 2]> + '_ {
    points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1))
        .map(|(a, b)| [a, b])
}
