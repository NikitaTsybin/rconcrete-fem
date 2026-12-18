//! Experimental mesh-independent cuts. Geometry in mm, F in kN, M in kN m.
use super::super::{line_forces, polygon};
use super::{boundary, control_edges, is_cut, Contour, CutResult, EdgeForce, Point, TRACE};
use crate::plan_trace::{geometry::inside, intersections::clip_segment};
use mini_fem::geo::{Area, BooleanOps, Centroid, Polygon};
use rstar::{
    primitives::{GeomWithData, Rectangle},
    RTree, AABB,
};
use std::collections::BTreeMap;

const EPS: f64 = 1e-4;
type Action = [f64; 3];

fn length(a: Point, b: Point) -> f64 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

fn about_origin(p: Point, [f, mx, my]: Action) -> Action {
    [f, mx - p[1] * f / 1000., my + p[0] * f / 1000.]
}

fn add(dst: &mut Action, src: Action, weight: f64) {
    for i in 0..3 {
        dst[i] += weight * src[i];
    }
}

fn orientation(p: &[Point]) -> f64 {
    let [x, y] = p[0];
    p.windows(2)
        .map(|w| (w[0][0] - x) * (w[1][1] - y) - (w[1][0] - x) * (w[0][1] - y))
        .sum::<f64>()
}

struct Region {
    id: u64,
    ring: Vec<Point>,
    domain: Polygon<f64>,
    sign: f64,
    coverage: Vec<Vec<[f64; 2]>>,
    balance: Action,
    result: CutResult,
}

pub(super) struct Cuts {
    regions: Vec<Region>,
    index: RTree<GeomWithData<Rectangle<Point>, usize>>,
    current: Vec<usize>,
    cell: Vec<Point>,
    actions: Vec<(Point, Action)>,
    owner: usize,
}

impl Cuts {
    pub(super) fn new(all: &[Contour]) -> Self {
        let mut regions = Vec::new();
        let mut entries = Vec::new();
        for c in all.iter().filter(|c| is_cut(c)) {
            let ring = c.points.clone();
            let mut result = CutResult::default();
            // Locate an error marker on this contour even before any
            // calculable edge forces exist.
            if let Some(&p) = ring.first().filter(|p| p.iter().all(|v| v.is_finite())) {
                result.center = p;
            }
            let area = if ring.len() < 3 {
                0.
            } else {
                orientation(&ring)
            };
            if !c.closed() || area.abs() < EPS || !area.is_finite() || !c.curves.is_empty() {
                result.base_diagnostic =
                    "Для независимого сечения нужен замкнутый многоугольник".into();
            } else if let Err(message) = crate::plan_trace::model::valid(&ring) {
                result.base_diagnostic = message;
            } else {
                let active = control_edges(c, all);
                for i in 0..ring.len() {
                    let ends = [ring[i], ring[(i + 1) % ring.len()]];
                    if length(ends[0], ends[1]) < EPS {
                        result.base_diagnostic = "Нулевая сторона контура суммирования".into();
                    }
                    result.direct_edges.push(EdgeForce {
                        index: i,
                        ends,
                        active: active.contains(&ends),
                        force: 0.,
                        mx_origin: 0.,
                        my_origin: 0.,
                        diagnostic: String::new(),
                    });
                }
                let bounds = AABB::from_points(&ring);
                entries.push(GeomWithData::new(
                    Rectangle::from_corners(bounds.lower(), bounds.upper()),
                    regions.len(),
                ));
            }
            regions.push(Region {
                id: c.id,
                domain: polygon(&ring),
                sign: area.signum(),
                coverage: vec![vec![]; ring.len()],
                ring,
                result,
                balance: [0.; 3],
            });
        }
        Self {
            regions,
            index: RTree::bulk_load(entries),
            current: vec![],
            cell: vec![],
            actions: vec![],
            owner: 0,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.regions.is_empty()
    }

    pub(super) fn start(
        &mut self,
        owner: usize,
        poly: &[Point],
        actions: impl IntoIterator<Item = (Point, Action)>,
    ) {
        self.current.clear();
        if poly.len() < 3 || self.is_empty() {
            return;
        }
        self.current.extend(
            self.index
                .locate_in_envelope_intersecting(&AABB::from_points(poly))
                .map(|entry| entry.data),
        );
        if self.current.is_empty() {
            return;
        }
        self.owner = owner;
        self.cell.clear();
        self.cell.extend_from_slice(poly);
        self.actions.clear();
        self.actions.extend(actions);
    }

    pub(super) fn integrate(
        &mut self,
        sample: &mut impl FnMut(Point) -> Option<(Action, Point)>,
        kirchhoff: bool,
    ) {
        if self.current.is_empty() {
            return;
        }
        let cell = polygon(&self.cell);
        let Some(center) = cell.centroid() else {
            return;
        };
        for i in self.current.drain(..) {
            let region = &mut self.regions[i];
            if !region.result.base_diagnostic.is_empty() {
                continue;
            }
            let outcome = region.visit(
                &cell,
                &self.cell,
                [center.x(), center.y()],
                &self.actions,
                self.owner,
                sample,
                kirchhoff,
            );
            if let Err(error) = outcome {
                region.result.base_diagnostic = error;
            }
        }
    }

    pub(super) fn finish(self) -> BTreeMap<u64, CutResult> {
        self.regions
            .into_iter()
            .map(|r| (r.id, r.finish()))
            .collect()
    }
}

impl Region {
    fn visit(
        &mut self,
        cell: &Polygon<f64>,
        poly: &[Point],
        center: Point,
        actions: &[(Point, Action)],
        owner: usize,
        sample: &mut impl FnMut(Point) -> Option<(Action, Point)>,
        kirchhoff: bool,
    ) -> Result<(), String> {
        let mut touched = false;
        for edge in &mut self.result.direct_edges {
            let [a, b] = edge.ends;
            for [p, q] in clip_segment(cell, [a, b]) {
                if length(p, q) < 1e-8 {
                    continue;
                }
                let mid = [(p[0] + q[0]) / 2., (p[1] + q[1]) / 2.];
                // Along a shared FE edge use only the interior trace.
                if boundary(mid, poly)
                    && self.sign
                        * ((q[0] - p[0]) * (center[1] - p[1]) - (q[1] - p[1]) * (center[0] - p[0]))
                        < 0.
                {
                    continue;
                }
                let value = line_forces::segment(p, q, self.sign, sample, kirchhoff)?;
                if !value.iter().all(|v| v.is_finite()) {
                    return Err("Нечисловые усилия в сечении КЭ".into());
                }
                edge.force += value[0];
                edge.mx_origin += value[1];
                edge.my_origin += value[2];
                self.coverage[edge.index].push([length(a, p), length(a, q)]);
                touched = true;
            }
        }
        let strict = |p| !boundary(p, &self.ring) && inside(p, &self.ring);
        // For a cell strictly inside the contour the two terms cancel.
        // Keep vertex contacts even if there is no positive-length cut.
        if !touched && !poly.iter().any(|&p| boundary(p, &self.ring)) {
            return Ok(());
        }
        self.result.elements += usize::from(touched);
        let part = cell.intersection(&self.domain);
        let Some(part_center) = part.centroid() else {
            return Ok(());
        };
        let fraction = (part.unsigned_area() / cell.unsigned_area()).clamp(0., 1.);
        if fraction == 0. {
            return Ok(());
        }
        // Discrete free body: sum the external resultants over the clipped
        // area and subtract strictly internal nodal actions. Internal nodal
        // pairs cancel, while transfers to columns, walls and links remain.
        let mut distributed = [0.; 3];
        for &(p, action) in actions {
            let v = about_origin(p, action);
            add(&mut distributed, v, 1.);
            if strict(p) {
                add(&mut self.balance, v, -1.);
            }
        }
        TRACE.with(|trace| {
            if let Some(forces) = trace.borrow().points.get(&owner) {
                for &(p, action) in forces {
                    let v = about_origin(p, action);
                    add(&mut distributed, v, -1.);
                    if strict(p) {
                        add(&mut self.balance, v, 1.);
                    }
                }
            }
        });
        // Pressure is constant on each loaded FE. Translate its first
        // moments from the cell centroid to the clipped area centroid.
        distributed[1] -= (part_center.y() - center[1]) * distributed[0] / 1000.;
        distributed[2] += (part_center.x() - center[0]) * distributed[0] / 1000.;
        add(&mut self.balance, distributed, fraction);
        Ok(())
    }

    fn finish(mut self) -> CutResult {
        let r = &mut self.result;
        let mut residual = self.balance;
        let mut perimeter = 0.;
        let mut center = [0.; 2];
        for edge in &r.direct_edges {
            let spans = &mut self.coverage[edge.index];
            spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
            let mut cursor = 0_f64;
            let len = length(edge.ends[0], edge.ends[1]);
            let valid = spans.iter().all(|&[lo, hi]| {
                let consecutive = (lo - cursor).abs() <= EPS;
                cursor = hi;
                consecutive
            });
            if (!valid || (cursor - len).abs() > EPS) && r.base_diagnostic.is_empty() {
                r.base_diagnostic =
                    format!("Сторона {} не покрыта плитой однократно", edge.index + 1);
            }
            perimeter += len;
            for d in 0..2 {
                center[d] += len * (edge.ends[0][d] + edge.ends[1][d]) * 0.5;
            }
            add(
                &mut residual,
                [edge.force, edge.mx_origin, edge.my_origin],
                -1.,
            );
        }
        if !residual.iter().all(|v| v.is_finite()) {
            r.base_diagnostic = "Не удалось восстановить баланс контура".into();
        }
        if !r.base_diagnostic.is_empty() || perimeter <= EPS {
            if perimeter > EPS {
                r.center = center.map(|s| s / perimeter);
            }
            r.diagnostic = r.base_diagnostic.clone();
            r.direct_edges.clear();
            return self.result;
        }
        // Uniform shear and couple corrections on the complete ring.
        // The extra shear acts at each side's midpoint, so its net lever
        // about the perimeter centroid is zero. Apply the mask afterwards.
        let center = center.map(|s| s / perimeter);
        r.patch_edges = r.direct_edges.clone();
        for edge in &mut r.patch_edges {
            let weight = length(edge.ends[0], edge.ends[1]) / perimeter;
            let [a, b] = edge.ends;
            let dx = (0.5 * (a[0] + b[0]) - center[0]) / 1000.;
            let dy = (0.5 * (a[1] + b[1]) - center[1]) / 1000.;
            edge.force += residual[0] * weight;
            edge.mx_origin += (residual[1] - dy * residual[0]) * weight;
            edge.my_origin += (residual[2] + dx * residual[0]) * weight;
        }
        r.edge_forces = r.patch_edges.clone();
        r.sum_active_edges();
        self.result
    }
}
