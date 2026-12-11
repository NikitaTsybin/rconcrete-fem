//! Visual load volumes in model millimetres; never changes FEM loads.
use super::*;
pub(super) fn height(kind: Kind) -> f64 {
    match kind {
        Kind::LoadArea | Kind::LoadHole => 250.,
        Kind::LoadLine => 350.,
        Kind::LoadPoint => 450.,
        _ => 0.,
    }
}
impl App {
    pub(super) fn spatial_line_load_path(&self, source: &Contour) -> Vec<[f64; 3]> {
        let mut path = if source.load.is_none() && source.placement.beam_z_mm.is_some() {
            self.source_beam_path(source)
        } else {
            let z = self.source_heights(source)[0];
            source.points.iter().map(|&[x, y]| [x, y, z]).collect()
        };
        if source.closed() && !path.is_empty() {
            path.push(path[0]);
        }
        path
    }

    pub(super) fn displayed_load_label_positions(&self, load: &Contour) -> Vec<Point> {
        if load.kind == Kind::LoadLine {
            let view = self.line_load_display(load);
            if view.clipped {
                let middle = |[a, b]: [[f64; 3]; 2]| [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
                if load.curves.is_empty() {
                    return view.edges.iter().copied().map(middle).collect();
                }
                let length = |[a, b]: [[f64; 3]; 2]| (b[0] - a[0]).hypot(b[1] - a[1]);
                return view
                    .edges
                    .iter()
                    .copied()
                    .max_by(|&a, &b| length(a).total_cmp(&length(b)))
                    .map(middle)
                    .into_iter()
                    .collect();
            }
        }
        load.load_label_positions()
    }

    pub(super) fn spatial_load_sources(&self) -> std::sync::Arc<Vec<Contour>> {
        if !self.show_loads && self.tree_load_selection.is_empty() {
            return std::sync::Arc::new(vec![]);
        }
        let mut key = self.view_key().to_vec();
        key.extend([
            self.spatial.source_revision as u64,
            self.show_loads as u64,
            self.drawing_visibility.loads[0] as u64,
            self.drawing_visibility.loads[1] as u64,
            self.drawing_visibility.loads[2] as u64,
        ]);
        if let Some((old, loads)) = &*self.spatial.load_sources.borrow() {
            if *old == key {
                return loads.clone();
            }
        }
        let mut out = self
            .contours
            .iter()
            .filter(|c| {
                matches!(c.kind, Kind::LoadArea | Kind::LoadLine | Kind::LoadPoint)
                    && self.contour_visible(c)
            })
            .cloned()
            .collect::<Vec<_>>();
        let weight = self
            .load_cases
            .iter()
            .filter(|c| c.kind == crate::plan_trace::loads::LoadType::SelfWeight)
            .filter_map(|c| self.displayed_load_factor(c.id))
            .sum::<f64>();
        if self.show_loads && weight.is_finite() && weight != 0. {
            for c in self.contours.iter().filter(|c| !self.object_hidden(c)) {
                let kind = match c.kind {
                    Kind::Slab
                        if self.drawing_visibility.loads[0]
                            && self
                                .materials
                                .get(&c.id)
                                .copied()
                                .unwrap_or_default()
                                .self_weight_kn_m2(self.gravity)
                                != 0. =>
                    {
                        Kind::LoadArea
                    }
                    Kind::Beam
                        if self.drawing_visibility.loads[1]
                            && self.support_height.beams.get(&c.id).is_some_and(|b| {
                                b.material.weight.in_units(self.load_units, self.gravity) != 0.
                            }) =>
                    {
                        Kind::LoadLine
                    }
                    Kind::Support
                        if self.drawing_visibility.loads[1]
                            && (self.building.enabled || self.support_height.enabled)
                            && self
                                .support_height
                                .materials
                                .get(&c.id)
                                .copied()
                                .unwrap_or_else(
                                    crate::plan_trace::fem::element::Material::wall_default,
                                )
                                .self_weight_kn_m2(self.gravity)
                                != 0. =>
                    {
                        Kind::LoadLine
                    }
                    _ => continue,
                };
                let mut source = c.clone();
                source.kind = kind;
                source.load = None;
                out.push(source);
            }
        }
        let out = std::sync::Arc::new(out);
        *self.spatial.load_sources.borrow_mut() = Some((key, out.clone()));
        out
    }
}
pub(super) fn offset(app: &App, c: &Contour) -> [f64; 3] {
    let direction = c
        .load
        .as_ref()
        .map_or(crate::plan_trace::loads::Direction::Z, |load| {
            load.direction
        });
    let sign = if app.displayed_load_value(c).is_some_and(|v| v < 0.) {
        -1.
    } else {
        1.
    };
    direction.force(-sign * height(c.kind))
}

pub(super) fn arrow(
    anchor: [f64; 3],
    axis: usize,
    tail: f64,
    moment: bool,
    mut triangle: impl FnMut([[f64; 3]; 3]),
) {
    let at = |radius: f64, angle: f64, axial: f64| {
        let mut point = anchor;
        point[axis] += axial;
        point[(axis + 1) % 3] += radius * angle.cos();
        point[(axis + 2) % 3] += radius * angle.sin();
        point
    };
    if moment {
        let step = -tail.signum() * 0.20;
        let tube = |angle: f64, phase: f64| at(180. + 12. * phase.cos(), angle, 12. * phase.sin());
        for i in 0..24 {
            let a = f64::from(i) * step;
            let b = a + step;
            for j in 0..6 {
                let p = j as f64 * std::f64::consts::TAU / 6.;
                let q = (j + 1) as f64 * std::f64::consts::TAU / 6.;
                let quad = [tube(a, p), tube(b, p), tube(b, q), tube(a, q)];
                triangle([quad[0], quad[1], quad[2]]);
                triangle([quad[0], quad[2], quad[3]]);
                if i == 0 {
                    triangle([at(180., 0., 0.), tube(0., q), tube(0., p)]);
                }
            }
        }
        let end = 24. * step;
        let center = at(180., end, 0.);
        let tip = at(180., end + 2.2 * step, 0.);
        let base = |phase: f64| {
            let mut p = center;
            p[axis] += 30. * phase.sin();
            p[(axis + 1) % 3] += 30. * phase.cos() * (end + 1.1 * step).cos();
            p[(axis + 2) % 3] += 30. * phase.cos() * (end + 1.1 * step).sin();
            p
        };
        for i in 0..8 {
            let a = i as f64 * std::f64::consts::TAU / 8.;
            let b = (i + 1) as f64 * std::f64::consts::TAU / 8.;
            triangle([tip, base(a), base(b)]);
            triangle([center, base(b), base(a)]);
        }
        // Radial leader ties the arc to the actual point of application.
        let leader = |r: f64, phase: f64| {
            let mut p = anchor;
            p[(axis + 1) % 3] += r;
            p[(axis + 2) % 3] += 5. * phase.sin();
            p[axis] += 5. * phase.cos();
            p
        };
        for i in 0..6 {
            let a = i as f64 * std::f64::consts::TAU / 6.;
            let b = (i + 1) as f64 * std::f64::consts::TAU / 6.;
            let quad = [
                leader(0., a),
                leader(180., a),
                leader(180., b),
                leader(0., b),
            ];
            triangle([quad[0], quad[1], quad[2]]);
            triangle([quad[0], quad[2], quad[3]]);
            triangle([anchor, leader(0., b), leader(0., a)]);
        }
        return;
    }
    let neck = 0.23 * tail;
    for i in 0..12 {
        let a = f64::from(i) * std::f64::consts::TAU / 12.;
        let b = f64::from(i + 1) * std::f64::consts::TAU / 12.;
        let quad = [
            at(9., a, neck),
            at(9., b, neck),
            at(9., b, tail),
            at(9., a, tail),
        ];
        triangle([quad[0], quad[1], quad[2]]);
        triangle([quad[0], quad[2], quad[3]]);
        triangle([anchor, at(48., a, neck), at(48., b, neck)]);
        triangle([at(0., 0., neck), at(48., b, neck), at(48., a, neck)]);
    }
}

/// Picking uses a light outline proxy, not the tessellated tube on every frame.
pub(super) fn moment_pick_faces(
    anchor: [f64; 3],
    axis: usize,
    tail: f64,
    mut face: impl FnMut(&[[f64; 3]]),
) {
    let at = |radius: f64, angle: f64, axial: f64| {
        let mut p = anchor;
        p[axis] += axial;
        p[(axis + 1) % 3] += radius * angle.cos();
        p[(axis + 2) % 3] += radius * angle.sin();
        p
    };
    let step = -tail.signum() * 0.2;
    for i in 0..24 {
        let a = i as f64 * step;
        let b = a + step;
        face(&[
            at(165., a, 0.),
            at(195., a, 0.),
            at(195., b, 0.),
            at(165., b, 0.),
            at(165., a, 0.),
        ]);
    }
    let end = 24. * step;
    let center = at(180., end, 0.);
    let tip = at(180., end + 2.2 * step, 0.);
    let base = |phase: f64| {
        let mut p = center;
        p[axis] += 30. * phase.sin();
        p[(axis + 1) % 3] += 30. * phase.cos() * (end + 1.1 * step).cos();
        p[(axis + 2) % 3] += 30. * phase.cos() * (end + 1.1 * step).sin();
        p
    };
    for i in 0..8 {
        face(&[
            tip,
            base(i as f64 * std::f64::consts::TAU / 8.),
            base((i + 1) as f64 * std::f64::consts::TAU / 8.),
            tip,
        ]);
    }
    face(&[anchor, at(180., 0., 0.)]);
}

pub(super) fn line_offset(app: &App, c: &Contour, a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    if c.load
        .as_ref()
        .is_some_and(|l| l.direction == crate::plan_trace::loads::Direction::NormalXoy)
    {
        let load = c.load.as_ref().unwrap();
        let sign = app.displayed_load_value(c).map_or(1., f64::signum);
        let [dx, dy, _] =
            load.direction
                .line_force(-sign * height(c.kind), [a[0], a[1]], [b[0], b[1]]);
        [dx, dy, 25.]
    } else {
        offset(app, c)
    }
}

pub(super) fn geometry(
    app: &App,
    center: [f64; 3],
    extent: f64,
    out: &mut Vec<spatial_depth::Vertex>,
) {
    let vertex = |p, ink| spatial_world::vertex(p, ink, center, extent);
    for c in app.spatial_load_sources().iter() {
        let line = (c.kind == Kind::LoadLine).then(|| app.line_load_display(c));
        let z = app.source_heights(&c)[0];
        let delta = offset(app, c);
        let raised = |p: [f64; 3]| std::array::from_fn(|i| p[i] + delta[i]);
        let axis = c.load.as_ref().map_or(2, |load| load.direction.index());
        let moment = c.load.as_ref().is_some_and(|load| load.moment);
        let ink = if c.kind == Kind::LoadPoint && app.is_selected(c.id) {
            Color32::YELLOW
        } else {
            app.source_ink(c)
        };
        let cap = ink.gamma_multiply(app.drawing_visibility.load_opacity);
        let side = cap;
        let mut quad = |q: [[f64; 3]; 4], color| {
            for ids in [[0, 1, 2], [0, 2, 3]] {
                out.extend(ids.map(|i| vertex(q[i], color)));
            }
        };
        match c.kind {
            Kind::LoadArea => {
                let fill = app.cached_load_fill(c);
                // Render only clipped boundary walls, never interior tessellation edges.
                for &[a, b] in &fill.boundary {
                    quad(
                        [
                            [a[0], a[1], z],
                            [b[0], b[1], z],
                            raised([b[0], b[1], z]),
                            raised([a[0], a[1], z]),
                        ],
                        side,
                    );
                }
                for t in &fill.triangles {
                    out.extend(t.map(|p| vertex(raised([p[0], p[1], z]), cap)));
                }
            }
            Kind::LoadLine => {
                for e in &line.as_ref().unwrap().edges {
                    let offset = line_offset(app, c, e[0], e[1]);
                    let end = |p: [f64; 3]| std::array::from_fn(|i| p[i] + offset[i]);
                    quad([e[0], e[1], end(e[1]), end(e[0])], side);
                }
            }
            _ => {}
        }
        if let Some(line) = line {
            for edge in &line.edges {
                let [dx, dy, dz] = line_offset(app, c, edge[0], edge[1]);
                for t in [0., 0.5, 1.] {
                    let anchor: [f64; 3] =
                        std::array::from_fn(|i| edge[0][i] + t * (edge[1][i] - edge[0][i]));
                    if axis == 3 {
                        let tail = dx.hypot(dy);
                        if tail <= 1e-12 {
                            continue;
                        }
                        arrow([0.; 3], 0, tail, false, |triangle| {
                            out.extend(triangle.map(|[u, v, w]| {
                                vertex(
                                    [
                                        anchor[0] + (dx * u - dy * v) / tail,
                                        anchor[1] + (dy * u + dx * v) / tail,
                                        anchor[2] + dz + w,
                                    ],
                                    cap,
                                )
                            }));
                        });
                    } else if delta[axis].abs() > 1e-12 {
                        arrow(anchor, axis, delta[axis], false, |triangle| {
                            out.extend(triangle.map(|p| vertex(p, cap)));
                        });
                    }
                }
            }
        } else if c.kind == Kind::LoadPoint || axis != 2 || delta[2] < 0. {
            let point = if c.kind == Kind::LoadPoint {
                c.points.first().copied()
            } else {
                c.load_label_positions().into_iter().next()
            };
            if let Some([x, y]) = point {
                arrow(
                    [x, y, z],
                    axis,
                    if moment && axis == 2 {
                        -delta[axis]
                    } else {
                        delta[axis]
                    },
                    moment,
                    |t| {
                        out.extend(t.map(|p| vertex(p, cap)));
                    },
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyphs_follow_each_global_axis_and_moment_sign() {
        for axis in 0..3 {
            let mut force = Vec::new();
            arrow([0.; 3], axis, -450., false, |t| force.extend(t));
            assert!(force.iter().all(|p| (-450.0..=0.0).contains(&p[axis])));
            assert!(force.iter().any(|p| p[axis] == -450.));
            for tail in [-450_f64, 450.] {
                let mut moment = Vec::new();
                arrow([0.; 3], axis, tail, true, |t| moment.push(t));
                assert!(moment.iter().flatten().any(|p| p[axis] > 1.));
                assert!(moment.iter().flatten().any(|p| p[axis] < -1.));
                assert!(moment.iter().flatten().any(|p| *p == [0.; 3]));
                assert_eq!(moment[0][2][(axis + 2) % 3].signum(), -tail.signum());
                let mut count = 0;
                moment_pick_faces([0.; 3], axis, tail, |_| count += 1);
                assert!(count <= 33);
            }
        }
    }
}
