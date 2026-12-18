//! Snap to original page paths, never to stroke caps, dash fragments or render triangles.
use super::{triangle_area, Clip};
use kurbo::{Affine, BezPath, PathSeg};
use std::mem::size_of;

type Edge = [[f32; 2]; 2];
const GROUP: usize = 32;
const MAX_LINES: usize = 1_000_000;

#[derive(Default, Debug)]
pub(crate) struct Lines {
    edges: Vec<Edge>,
    bounds: Vec<Edge>,
    pub(crate) omitted: bool,
}

fn range(e: Edge) -> Edge {
    let [a, b] = e;
    [
        [a[0].min(b[0]), a[1].min(b[1])],
        [a[0].max(b[0]), a[1].max(b[1])],
    ]
}

fn overlaps([a, b]: Edge, [lo, hi]: Edge) -> bool {
    a[0] <= hi[0] && a[1] <= hi[1] && b[0] >= lo[0] && b[1] >= lo[1]
}

// Keep spatially close lines together. Partition in the worker, then rebuild
// only the small directory of group bounds when receiving the page.
fn partition(edges: &mut [Edge], axis: usize) {
    if edges.len() <= GROUP {
        return;
    }
    let mid = edges.len().div_ceil(GROUP) / 2 * GROUP;
    let center = |e: &Edge| e[0][axis] + e[1][axis];
    edges.select_nth_unstable_by(mid, |a, b| center(a).total_cmp(&center(b)));
    let (a, b) = edges.split_at_mut(mid);
    partition(a, 1 - axis);
    partition(b, 1 - axis);
}

impl Lines {
    pub(super) fn bytes(&self) -> usize {
        (self.edges.len() + self.bounds.len()) * size_of::<Edge>()
    }
    fn omit(&mut self) {
        *self = Self {
            omitted: true,
            ..Default::default()
        };
    }
    pub(super) fn finish(&mut self, budget: usize) {
        if (self.edges.len() + self.edges.len().div_ceil(GROUP)) * size_of::<Edge>() > budget {
            self.omit();
            return;
        }
        self.edges.shrink_to_fit();
        partition(&mut self.edges, 0);
        self.index();
    }
    fn index(&mut self) {
        self.bounds = self
            .edges
            .chunks(GROUP)
            .map(|chunk| {
                let mut bounds = [[1., 1.], [0., 0.]];
                for &[x, y] in chunk.iter().flatten() {
                    bounds[0][0] = x.min(bounds[0][0]);
                    bounds[0][1] = y.min(bounds[0][1]);
                    bounds[1][0] = x.max(bounds[1][0]);
                    bounds[1][1] = y.max(bounds[1][1]);
                }
                bounds
            })
            .collect();
    }
    pub(super) fn encode(&self, out: &mut Vec<u8>) {
        let n = if self.omitted {
            u32::MAX
        } else {
            self.edges.len() as u32
        };
        out.extend(n.to_le_bytes());
        out.extend(bytemuck::cast_slice(&self.edges));
    }
    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        let n = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?);
        if n == u32::MAX && bytes.len() == 4 {
            return Some(Self {
                omitted: true,
                ..Default::default()
            });
        }
        if n as usize > MAX_LINES || bytes.len() != 4 + n as usize * size_of::<Edge>() {
            return None;
        }
        let mut lines = Self::default();
        lines.edges = bytes[4..]
            .chunks_exact(16)
            .map(bytemuck::pod_read_unaligned)
            .collect();
        if lines
            .edges
            .iter()
            .flatten()
            .flatten()
            .any(|v| !(0. ..=1.).contains(v))
        {
            return None;
        }
        lines.index();
        Some(lines)
    }

    // Coordinates in the UI start at the bottom left. PDF render UV starts at the top left.
    pub(crate) fn visit(
        &self,
        size: [f64; 2],
        p: [f64; 2],
        radius: f64,
        mut emit: impl FnMut([[f64; 2]; 2]),
    ) {
        let uv = |x: f64, y: f64| [(x / size[0]) as f32, (1. - y / size[1]) as f32];
        let query = [
            uv(p[0] - radius, p[1] + radius),
            uv(p[0] + radius, p[1] - radius),
        ];
        for (bounds, edges) in self.bounds.iter().zip(self.edges.chunks(GROUP)) {
            if !overlaps(*bounds, query) {
                continue;
            }
            for &edge in edges {
                if overlaps(range(edge), query) {
                    emit(edge.map(|[x, y]| [x as f64 * size[0], (1. - y as f64) * size[1]]));
                }
            }
        }
    }

    pub(super) fn collect(&mut self, path: &BezPath, transform: Affine, clip: &Clip) {
        if self.omitted || clip.rect.is_zero_area() {
            return;
        }
        for seg in path.segments() {
            if self.edges.len() >= MAX_LINES {
                self.omit();
                return;
            }
            match seg {
                PathSeg::Line(l) => self.clip_line([l.p0, l.p1], transform, clip),
                PathSeg::Quad(q) => {
                    for p in [q.p0, q.p2] {
                        self.clip_line([p, p], transform, clip);
                    }
                }
                PathSeg::Cubic(c) => {
                    for p in [c.p0, c.p3] {
                        self.clip_line([p, p], transform, clip);
                    }
                }
            }
            if self.edges.len() > MAX_LINES {
                self.omit();
                return;
            }
        }
    }
    fn clip_line(&mut self, line: [kurbo::Point; 2], transform: Affine, clip: &Clip) {
        let [a, b] = line.map(|p| transform * p);
        if !a.is_finite() || !b.is_finite() {
            return;
        }
        let mut interval = [0., 1.];
        for [u, v] in [
            [a.x - clip.rect.x0, b.x - clip.rect.x0],
            [clip.rect.x1 - a.x, clip.rect.x1 - b.x],
            [a.y - clip.rect.y0, b.y - clip.rect.y0],
            [clip.rect.y1 - a.y, clip.rect.y1 - b.y],
        ] {
            if !half_plane(&mut interval, u, v) {
                return;
            }
        }
        let at = |t: f64| {
            let p = a.lerp(b, t);
            [p.x.clamp(0., 1.) as f32, p.y.clamp(0., 1.) as f32]
        };
        let edge = interval.map(at);
        if clip.complex.is_empty() {
            self.edges.push(edge);
            return;
        }
        // Intersect the visible intervals of the line with each successive mask.
        // Merge adjoining pieces to avoid introducing nodes at internal diagonals.
        let [lo, hi] = range(edge);
        let bounds = rstar::AABB::from_corners(lo, hi);
        let mut visible = vec![[0_f64, 1.]];
        for tree in &clip.complex {
            let mut pieces = Vec::new();
            for tri in tree.locate_in_envelope_intersecting(&bounds) {
                let [p, q, r] = tri.points;
                let area = triangle_area(p, q, r);
                if area.abs() < 1e-15 {
                    continue;
                }
                let mut span = [0., 1.];
                if [(p, q), (q, r), (r, p)].into_iter().all(|(u, v)| {
                    let [s, t] = edge.map(|x| triangle_area(u, v, x) * area.signum());
                    half_plane(&mut span, s, t)
                }) {
                    pieces.push(span);
                }
            }
            pieces.sort_unstable_by(|x, y| x[0].total_cmp(&y[0]));
            let mut next: Vec<[f64; 2]> = Vec::new();
            let mut i = 0;
            for [start, end] in pieces {
                while i < visible.len() && visible[i][1] < start {
                    i += 1;
                }
                for &[s, t] in &visible[i..] {
                    if s > end {
                        break;
                    }
                    let seg = [s.max(start), t.min(end)];
                    if let Some(last) = next.last_mut().filter(|v| v[1] + 1e-7 >= seg[0]) {
                        last[1] = last[1].max(seg[1]);
                    } else {
                        next.push(seg);
                    }
                }
            }
            if next.is_empty() {
                return;
            }
            visible = next;
        }
        for segment in visible {
            self.edges
                .push(segment.map(|u| at(interval[0] + (interval[1] - interval[0]) * u)));
        }
    }
}

fn half_plane(span: &mut [f64; 2], a: f64, b: f64) -> bool {
    if a < 0. && b < 0. {
        return false;
    }
    if a < 0. {
        span[0] = span[0].max(a / (a - b));
    }
    if b < 0. {
        span[1] = span[1].min(a / (a - b));
    }
    span[0] <= span[1]
}
