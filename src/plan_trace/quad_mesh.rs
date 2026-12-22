//! Conforming convex four-node element topology from adjacent triangles.
//! Paired triangles remain rendering/search tessellation only. FEM uses MITC4.
use super::meshing::Backend;
use super::{
    geometry::Point,
    meshing::{Mesh, Quad},
};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, BinaryHeap},
};
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Options {
    pub backend: super::meshing::Backend,
    pub merge: bool,
    pub optimise: bool,
    pub adaptive_smoothing: bool,
    pub flip_free_diagonals: bool,
    pub align_joints: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            backend: Default::default(),
            merge: false,
            optimise: false,
            adaptive_smoothing: false,
            flip_free_diagonals: false,
            align_joints: true,
        }
    }
}
impl Options {
    pub fn merge_quads(self) -> bool {
        self.merge || self.backend.experimental_quads()
    }
}

pub(super) fn axis_aligned_rectangle(points: [Point; 4]) -> bool {
    const TOL: f64 = 1e-6;
    let axis = |a: Point, b: Point| match ((b[0] - a[0]).abs() <= TOL, (b[1] - a[1]).abs() <= TOL) {
        (false, true) => Some(0),
        (true, false) => Some(1),
        _ => None,
    };
    let Some(first) = axis(points[0], points[1]) else {
        return false;
    };
    (1..4).all(|i| axis(points[i], points[(i + 1) % 4]) == Some((first + i) % 2))
}

fn right_angled(points: [Point; 4]) -> bool {
    (0..4).all(|i| {
        let [a, b, c] = [points[i], points[(i + 1) % 4], points[(i + 2) % 4]];
        let u = [b[0] - a[0], b[1] - a[1]];
        let v = [c[0] - b[0], c[1] - b[1]];
        (u[0] * v[0] + u[1] * v[1]).abs() <= 1e-8 * u[0].hypot(u[1]) * v[0].hypot(v[1])
    })
}

struct Candidate {
    score: f64,
    triangles: [usize; 2],
    nodes: [usize; 4],
    diagonal: [usize; 2],
    rectangle: bool,
}

impl Candidate {
    fn other(&self, triangle: usize) -> usize {
        let [a, b] = self.triangles;
        if a == triangle {
            b
        } else {
            a
        }
    }

    fn accept_if_free(&self, index: usize, matching: &mut [Option<usize>]) -> bool {
        let [a, b] = self.triangles;
        if matching[a].is_some() || matching[b].is_some() {
            return false;
        }
        matching[a] = Some(index);
        matching[b] = Some(index);
        true
    }
}

fn pair_from_boundary(
    mesh: &Mesh,
    adjacency: &BTreeMap<[usize; 2], Vec<usize>>,
    candidates: &[Candidate],
    neighbours: &[Vec<usize>],
    matching: &mut [Option<usize>],
) {
    let mut front = vec![0_u8; matching.len()];
    let mut adjacent = vec![Vec::new(); matching.len()];
    for (edge, triangles) in adjacency {
        if let &[a, b] = triangles.as_slice() {
            if !mesh.constrained_edges.contains(edge)
                && mesh.elements[a].supports == mesh.elements[b].supports
            {
                adjacent[a].push(b);
                adjacent[b].push(a);
                front[a] += u8::from(matching[b].is_some());
                front[b] += u8::from(matching[a].is_some());
                continue;
            }
        }
        for &t in triangles {
            front[t] += 1;
        }
    }
    let mut queue = BinaryHeap::new();
    let queue_candidate = |queue: &mut BinaryHeap<_>, index: usize, front: &[u8]| {
        let candidate = &candidates[index];
        let [a, b] = candidate.triangles;
        let exposed = front[a] + front[b];
        if candidate.score >= 0.20 && exposed > 0 {
            queue.push((exposed, Reverse(index)));
        }
    };
    for index in 0..candidates.len() {
        queue_candidate(&mut queue, index, &front);
    }
    while let Some((exposed, Reverse(index))) = queue.pop() {
        let candidate = &candidates[index];
        let [a, b] = candidate.triangles;
        if front[a] + front[b] != exposed || !candidate.accept_if_free(index, matching) {
            continue;
        }
        for &triangle in adjacent[a].iter().chain(&adjacent[b]) {
            if matching[triangle].is_none() {
                front[triangle] += 1;
                for &index in &neighbours[triangle] {
                    queue_candidate(&mut queue, index, &front);
                }
            }
        }
    }
}

fn edge(a: usize, b: usize) -> [usize; 2] {
    [a.min(b), a.max(b)]
}
fn cross(a: Point, b: Point, c: Point) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}
pub(super) fn quality(p: [Point; 4]) -> f64 {
    let mut score = 1_f64;
    let mut lengths = [0.; 4];
    let orientation = cross(p[0], p[1], p[2]).signum();
    for i in 0..4 {
        let a = p[(i + 3) % 4];
        let b = p[i];
        let c = p[(i + 1) % 4];
        let u = [a[0] - b[0], a[1] - b[1]];
        let v = [c[0] - b[0], c[1] - b[1]];
        let l = u[0].hypot(u[1]);
        let r = v[0].hypot(v[1]);
        if l <= 1e-6 || r <= 1e-6 || cross(a, b, c) * orientation <= 1e-8 {
            return 0.;
        }
        lengths[i] = r;
        score = score.min(1. - ((u[0] * v[0] + u[1] * v[1]) / (l * r)).abs());
    }
    let lo = lengths.into_iter().fold(f64::INFINITY, f64::min);
    let hi = lengths.into_iter().fold(0., f64::max);
    if hi > 4. * lo {
        return 0.;
    }
    score * (lo / hi).sqrt()
}

type Adjacency = BTreeMap<[usize; 2], Vec<usize>>;

fn triangle_edges([a, b, c]: [usize; 3]) -> [[usize; 2]; 3] {
    [edge(a, b), edge(b, c), edge(c, a)]
}

fn pair_nodes(a: &[usize; 3], b: &[usize; 3], shared: [usize; 2]) -> Option<[usize; 4]> {
    let pa = *a.iter().find(|n| !shared.contains(n))?;
    let pb = *b.iter().find(|n| !shared.contains(n))?;
    (pa != pb).then_some([pa, shared[0], pb, shared[1]])
}

fn same_domain(mesh: &Mesh, a: usize, b: usize) -> bool {
    mesh.element_floor(a) == mesh.element_floor(b)
        && mesh.elements[a].supports == mesh.elements[b].supports
}

fn candidate(
    mesh: &Mesh,
    backend: Backend,
    triangles: [usize; 2],
    shared: [usize; 2],
    mut nodes: [usize; 4],
) -> Option<Candidate> {
    let [a, b, c, _] = nodes.map(|n| mesh.nodes[n].xy);
    if cross(a, b, c) < 0. {
        nodes.reverse();
    }
    let points = nodes.map(|n| mesh.nodes[n].xy);
    let score = quality(points);
    // Reject concave, nearly triangular, or excessively stretched candidates.
    if score < 0.10 {
        return None;
    }
    let rectangle = match backend {
        Backend::SpadeFront | Backend::SpadeSupports => right_angled(points),
        Backend::SpadeRegular => axis_aligned_rectangle(points),
        _ => false,
    };
    Some(Candidate {
        score,
        triangles,
        nodes,
        diagonal: shared,
        rectangle,
    })
}

fn create_quad(mesh: &mut Mesh, candidate: &Candidate) {
    mesh.quads.push(Quad {
        id: mesh.elements[candidate.triangles[0]].id,
        nodes: candidate.nodes,
        display_triangles: candidate.triangles.map(|i| mesh.elements[i].id),
        diagonal: candidate.diagonal,
    });
}

fn same_flip_domain(mesh: &Mesh, a: usize, b: usize) -> bool {
    same_domain(mesh, a, b)
        && mesh
            .building
            .as_ref()
            .is_none_or(|data| data.element_slabs[a] == data.element_slabs[b])
}

fn triangle_quality(points: [Point; 3], area: f64) -> f64 {
    let squared_lengths = (0..3).map(|j| {
        let a = points[j];
        let b = points[(j + 1) % 3];
        (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)
    });
    2. * 3_f64.sqrt() * area.abs() / squared_lengths.sum::<f64>().max(1e-30)
}

/// A free vertex with four incident triangles can be removed without changing
/// the surrounding edges. Do this before node numbering and store the quad
/// with two triangles for display and point location.
pub(super) fn merge_four_triangle_fans(
    raw: &mut super::mesh_backend::Raw,
    pinned: &[spade::handles::FixedVertexHandle],
    allowed: impl Fn(Point, f64) -> bool,
) {
    let protected = raw
        .constraints
        .iter()
        .flatten()
        .copied()
        .chain(pinned.iter().map(|p| p.index()))
        .collect::<BTreeSet<_>>();
    let mut adjacent = vec![([0; 4], 0); raw.points.len()];
    for (index, triangle) in raw.triangles.iter().enumerate() {
        for &node in triangle {
            let (fan, count) = &mut adjacent[node];
            if *count < 4 {
                fan[*count] = index;
            }
            *count += 1;
        }
    }
    let mut patches = Vec::new();
    for (center, (fan, count)) in adjacent.into_iter().enumerate() {
        if count != 4 || protected.contains(&center) {
            continue;
        }
        let rim = fan.map(|i| {
            let t = raw.triangles[i];
            let j = t.iter().position(|&n| n == center).unwrap();
            [t[(j + 1) % 3], t[(j + 2) % 3]]
        });
        let [a, b] = rim[0];
        let Some(c) = rim.iter().find_map(|&[from, to]| (from == b).then_some(to)) else {
            continue;
        };
        let Some(d) = rim.iter().find_map(|&[from, to]| (from == c).then_some(to)) else {
            continue;
        };
        if !rim.contains(&[d, a]) || a == c || b == d {
            continue;
        }
        let mut quad = [a, b, c, d];
        let p = quad.map(|n| raw.points[&n]);
        let score = quality(p);
        let area = (cross(p[0], p[1], p[2]) + cross(p[0], p[2], p[3])) * 0.5;
        if score < 0.30 || area <= 0. || !allowed(raw.points[&center], area) {
            continue;
        }
        let diagonal_score = |i: usize| {
            [
                [p[i], p[(i + 1) % 4], p[(i + 2) % 4]],
                [p[i], p[(i + 2) % 4], p[(i + 3) % 4]],
            ]
            .into_iter()
            .map(|t| triangle_quality(t, cross(t[0], t[1], t[2])))
            .fold(1., f64::min)
        };
        if diagonal_score(1) > diagonal_score(0) {
            quad.rotate_left(1);
        }
        patches.push((score, fan, quad));
    }
    patches.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut used = vec![false; raw.triangles.len()];
    let mut removed = vec![false; raw.triangles.len()];
    for (_, fan, quad) in patches {
        if fan.iter().any(|&i| used[i]) {
            continue;
        }
        let [a, b, c, d] = quad;
        raw.triangles[fan[0]] = [a, b, c];
        raw.triangles[fan[1]] = [a, c, d];
        removed[fan[2]] = true;
        removed[fan[3]] = true;
        for i in fan {
            used[i] = true;
        }
        raw.quads.push(quad);
    }
    if raw.quads.is_empty() {
        return;
    }
    let mut i = 0;
    raw.triangles.retain(|_| {
        let keep = !removed[i];
        i += 1;
        keep
    });
}

fn flip_free_diagonals(
    mesh: &mut Mesh,
    backend: Backend,
    adjacency: &mut Adjacency,
    paired: &mut [bool],
    rectangular_nodes: &mut BTreeSet<usize>,
) {
    let mut protected = mesh.constrained_edges.clone();
    if let Some(building) = &mesh.building {
        protected.extend(building.beams.iter().map(|b| edge(b.nodes[0], b.nodes[1])));
    }
    let mut edges = mesh.edges.iter().copied().collect::<BTreeSet<_>>();
    for _ in 0..2 {
        let mut changed = false;
        let sides = adjacency.keys().copied().collect::<Vec<_>>();
        for shared in sides {
            let Some(&[a, b]) = adjacency.get(&shared).map(Vec::as_slice) else {
                continue;
            };
            if paired[a]
                || paired[b]
                || protected.contains(&shared)
                || !same_flip_domain(mesh, a, b)
            {
                continue;
            }
            let Some([p, u, q, v]) =
                pair_nodes(&mesh.elements[a].nodes, &mesh.elements[b].nodes, shared)
            else {
                continue;
            };
            let alternative = edge(p, q);
            if edges.contains(&alternative) || adjacency.contains_key(&alternative) {
                continue;
            }
            let points = |nodes: [usize; 3]| nodes.map(|n| mesh.nodes[n].xy);
            let measure = |nodes: [usize; 3]| {
                let xy = points(nodes);
                let area = cross(xy[0], xy[1], xy[2]);
                (area, triangle_quality(xy, area))
            };
            let previous = [mesh.elements[a].nodes, mesh.elements[b].nodes];
            let [(area_a, quality_a), (area_b, quality_b)] = previous.map(measure);
            if !area_a.is_finite() || !area_b.is_finite() || area_a * area_b <= 0. {
                continue;
            }
            let mut proposed = [[p, u, q], [p, q, v]];
            let [(x, _), (y, _)] = proposed.map(measure);
            if !x.is_finite() || !y.is_finite() || x * y <= 0. {
                continue;
            }
            if x.signum() != area_a.signum() {
                for triangle in &mut proposed {
                    triangle.swap(1, 2);
                }
            }
            let area = area_a + area_b;
            let [(new_a, score_a), (new_b, score_b)] = proposed.map(measure);
            if (new_a + new_b - area).abs() > area.abs() * 1e-8
                || proposed
                    .iter()
                    .any(|&n| super::meshing::numerical_sliver(points(n)))
            {
                continue;
            }
            let before = quality_a.min(quality_b);
            let after = score_a.min(score_b);
            let mut neighbours = Vec::new();
            // Existing quads stay paired. Only consider a new pairing across an exterior
            // side of this patch with a still-unpaired triangle outside it.
            for (i, nodes) in [a, b].into_iter().zip(proposed) {
                for side in triangle_edges(nodes) {
                    let Some(&[j, k]) = adjacency.get(&side).map(Vec::as_slice) else {
                        continue;
                    };
                    if protected.contains(&side) {
                        continue;
                    }
                    let other = if j == a || j == b { k } else { j };
                    if paired[other] || !same_flip_domain(mesh, i, other) {
                        continue;
                    }
                    let Some(nodes) = pair_nodes(&nodes, &mesh.elements[other].nodes, side) else {
                        continue;
                    };
                    if let Some(c) = candidate(mesh, backend, [i, other], side, nodes) {
                        if c.score >= 0.20 {
                            neighbours.push(c);
                        }
                    }
                }
            }
            if after < before * 0.9 || (neighbours.is_empty() && after <= before + 0.02) {
                continue;
            }
            adjacency.remove(&shared);
            edges.remove(&shared);
            edges.insert(alternative);
            for (i, old) in [a, b].into_iter().zip(previous) {
                for side in triangle_edges(old) {
                    if let Some(triangles) = adjacency.get_mut(&side) {
                        triangles.retain(|&index| index != i);
                    }
                }
            }
            for (i, nodes) in [a, b].into_iter().zip(proposed) {
                mesh.elements[i].nodes = nodes;
                for side in triangle_edges(nodes) {
                    adjacency.entry(side).or_default().push(i);
                }
            }
            neighbours.sort_by(|a, b| {
                b.rectangle
                    .cmp(&a.rectangle)
                    .then(b.score.total_cmp(&a.score))
                    .then(a.triangles.cmp(&b.triangles))
            });
            for c in neighbours {
                let [a, b] = c.triangles;
                if !paired[a] && !paired[b] {
                    paired[a] = true;
                    paired[b] = true;
                    if c.rectangle {
                        rectangular_nodes.extend(c.nodes);
                    }
                    create_quad(mesh, &c);
                }
            }
            changed = true;
        }
        if !changed {
            break;
        }
    }
    mesh.edges = edges.into_iter().collect();
}

pub fn process(mut mesh: Mesh, options: Options) -> Result<Mesh, String> {
    if options.backend == Backend::Gmsh {
        super::limits::check(
            mesh.nodes.len(),
            mesh.elements.len().saturating_sub(mesh.quads.len()),
        )?;
        return Ok(mesh);
    }
    if !options.merge_quads() {
        super::limits::check(
            mesh.nodes.len(),
            mesh.elements.len().saturating_sub(mesh.quads.len()),
        )?;
        return Ok(mesh);
    }
    let mut adjacency = Adjacency::new();
    let taken = mesh
        .quads
        .iter()
        .flat_map(|q| q.display_triangles)
        .collect::<BTreeSet<_>>();
    let already_paired = mesh
        .elements
        .iter()
        .map(|t| taken.contains(&t.id))
        .collect::<Vec<_>>();
    for (i, t) in mesh.elements.iter().enumerate() {
        for side in triangle_edges(t.nodes) {
            adjacency.entry(side).or_default().push(i);
        }
    }
    let collect_candidates = |mesh: &Mesh| {
        adjacency
            .iter()
            .filter_map(|(&shared, tris)| {
                let &[a, b] = tris.as_slice() else {
                    return None;
                };
                if already_paired[a]
                    || already_paired[b]
                    || mesh.constrained_edges.contains(&shared)
                    || !same_domain(mesh, a, b)
                {
                    return None;
                }
                let nodes = pair_nodes(&mesh.elements[a].nodes, &mesh.elements[b].nodes, shared)?;
                candidate(mesh, options.backend, [a, b], shared, nodes)
            })
            .collect::<Vec<_>>()
    };
    let fixed_quad_nodes = mesh
        .quads
        .iter()
        .flat_map(|quad| quad.nodes)
        .collect::<BTreeSet<_>>();
    let mut rectangular_nodes = fixed_quad_nodes.clone();
    let regular = options.backend.experimental_quads();
    if options.optimise && (!regular || options.adaptive_smoothing) {
        if regular {
            rectangular_nodes.extend(
                collect_candidates(&mesh)
                    .into_iter()
                    .filter(|c| c.rectangle)
                    .flat_map(|c| c.nodes),
            );
        }
        smooth_triangles(&mut mesh, &rectangular_nodes, options.adaptive_smoothing);
    }
    let mut candidates = collect_candidates(&mesh);
    candidates.sort_by(|a, b| {
        b.rectangle
            .cmp(&a.rectangle)
            .then(b.score.total_cmp(&a.score))
            .then(a.triangles.cmp(&b.triangles))
    });
    let mut neighbours = vec![Vec::<usize>::new(); mesh.elements.len()];
    let mut matching = vec![None; mesh.elements.len()];
    for (i, candidate) in candidates.iter().enumerate() {
        for t in candidate.triangles {
            neighbours[t].push(i);
        }
        if candidate.rectangle {
            candidate.accept_if_free(i, &mut matching);
        }
    }
    if options.backend == Backend::SpadeFront {
        pair_from_boundary(&mesh, &adjacency, &candidates, &neighbours, &mut matching);
    }
    for (i, candidate) in candidates.iter().enumerate().filter(|(_, c)| !c.rectangle) {
        candidate.accept_if_free(i, &mut matching);
    }
    // A locally best pair can strand two otherwise pairable neighbours. Repair
    // short augmenting paths, retaining convexity/constraint checks and a
    // stricter quality floor rather than forcing every triangle into a quad.
    for _ in 0..4 {
        let mut changed = false;
        for u in 0..matching.len() {
            if matching[u].is_some() {
                continue;
            }
            'search: for &a in &neighbours[u] {
                let v = candidates[a].other(u);
                let Some(old) = matching[v] else { continue };
                if candidates[old].rectangle {
                    continue;
                }
                let w = candidates[old].other(v);
                for &b in &neighbours[w] {
                    let x = candidates[b].other(w);
                    if x == u || matching[x].is_some() {
                        continue;
                    }
                    if candidates[a].score.min(candidates[b].score) < 0.20
                        || candidates[a].score + candidates[b].score < candidates[old].score * 0.45
                    {
                        continue;
                    }
                    matching[u] = Some(a);
                    matching[v] = Some(a);
                    matching[w] = Some(b);
                    matching[x] = Some(b);
                    changed = true;
                    break 'search;
                }
            }
        }
        if !changed {
            break;
        }
    }
    rectangular_nodes = fixed_quad_nodes;
    for i in matching.iter().copied().flatten().collect::<BTreeSet<_>>() {
        let candidate = &candidates[i];
        if candidate.rectangle && options.optimise {
            rectangular_nodes.extend(candidate.nodes);
        }
        create_quad(&mut mesh, candidate);
    }
    if options.flip_free_diagonals {
        let mut paired = matching
            .iter()
            .zip(already_paired)
            .map(|(m, taken)| m.is_some() || taken)
            .collect::<Vec<_>>();
        flip_free_diagonals(
            &mut mesh,
            options.backend,
            &mut adjacency,
            &mut paired,
            &mut rectangular_nodes,
        );
    }
    // Keep tessellation edges for legacy triangle-only paths; MITC4 has no diagonal DOFs.
    if options.optimise {
        optimise(&mut mesh, &rectangular_nodes, options.adaptive_smoothing);
        if options.backend.advancing_front() {
            let quad_nodes = mesh.quads.iter().flat_map(|quad| quad.nodes).collect();
            smooth_triangles(&mut mesh, &quad_nodes, options.adaptive_smoothing);
        }
    }
    super::limits::check(
        mesh.nodes.len(),
        mesh.elements.len().saturating_sub(mesh.quads.len()),
    )?;
    Ok(mesh)
}
fn try_smoothing_step(
    mesh: &mut Mesh,
    node: usize,
    mean: Point,
    adaptive: bool,
    mut acceptable: impl FnMut(&Mesh) -> bool,
) -> bool {
    let before = mesh.nodes[node].xy;
    let target = [(before[0] + mean[0]) * 0.5, (before[1] + mean[1]) * 0.5];
    if target.iter().any(|v| !v.is_finite()) {
        return false;
    }
    mesh.nodes[node].xy = target;
    if acceptable(mesh) {
        return true;
    }
    if adaptive {
        for fraction in [0.25, 0.125, 0.0625] {
            mesh.nodes[node].xy =
                std::array::from_fn(|i| before[i] + fraction * (mean[i] - before[i]));
            if acceptable(mesh) {
                return true;
            }
        }
    }
    mesh.nodes[node].xy = before;
    false
}

/// Improve the free-node stars before pairing. In particular, triangle-only
/// transition patches around short internal constraints otherwise never reach
/// the quad optimiser. Never move a geometric constraint or load attachment.
fn smooth_triangles(mesh: &mut Mesh, fixed_nodes: &BTreeSet<usize>, adaptive: bool) {
    let mut incident = vec![Vec::new(); mesh.nodes.len()];
    let mut neighbours = vec![BTreeSet::new(); mesh.nodes.len()];
    for (i, t) in mesh.elements.iter().enumerate() {
        for &n in &t.nodes {
            incident[n].push(i);
            neighbours[n].extend(t.nodes.into_iter().filter(|&j| j != n));
        }
    }
    let score = |mesh: &Mesh, i: usize| {
        let p = mesh.elements[i].nodes.map(|n| mesh.nodes[n].xy);
        triangle_quality(p, cross(p[0], p[1], p[2]))
    };
    for _ in 0..6 {
        let mut changed = false;
        for n in 0..mesh.nodes.len() {
            if mesh.constrained_nodes.contains(&n)
                || fixed_nodes.contains(&n)
                || neighbours[n].is_empty()
            {
                continue;
            }
            let mean = neighbours[n]
                .iter()
                .fold([0., 0.], |s, &j| {
                    [s[0] + mesh.nodes[j].xy[0], s[1] + mesh.nodes[j].xy[1]]
                })
                .map(|v| v / neighbours[n].len() as f64);
            let old = incident[n]
                .iter()
                .map(|&i| score(mesh, i))
                .collect::<Vec<_>>();
            let areas = incident[n]
                .iter()
                .map(|&i| {
                    let p = mesh.elements[i].nodes.map(|j| mesh.nodes[j].xy);
                    cross(p[0], p[1], p[2])
                })
                .collect::<Vec<_>>();
            let min = |v: &[f64]| v.iter().copied().fold(1_f64, f64::min);
            let mut new = Vec::with_capacity(old.len());
            changed |= try_smoothing_step(mesh, n, mean, adaptive, |mesh| {
                let valid = incident[n].iter().zip(&areas).all(|(&i, &area)| {
                    let p = mesh.elements[i].nodes.map(|j| mesh.nodes[j].xy);
                    cross(p[0], p[1], p[2]) * area.signum() > area.abs() * 0.05
                });
                new.clear();
                new.extend(incident[n].iter().map(|&i| score(mesh, i)));
                valid
                    && min(&new) >= min(&old) - 1e-12
                    && new.iter().sum::<f64>() > old.iter().sum::<f64>() + 1e-8
            });
        }
        if !changed {
            break;
        }
    }
}
fn optimise(mesh: &mut Mesh, fixed_nodes: &BTreeSet<usize>, adaptive: bool) {
    let n = mesh.nodes.len();
    let mut neighbours = vec![BTreeSet::new(); n];
    let mut incident_tri = vec![Vec::new(); n];
    let mut incident_quad = vec![Vec::new(); n];
    for [a, b] in mesh.visible_edges() {
        neighbours[a].insert(b);
        neighbours[b].insert(a);
    }
    for (i, t) in mesh.elements.iter().enumerate() {
        for &node in &t.nodes {
            incident_tri[node].push(i);
        }
    }
    for (i, q) in mesh.quads.iter().enumerate() {
        for &node in &q.nodes {
            incident_quad[node].push(i);
        }
    }
    for _ in 0..8 {
        let mut changed = false;
        for node in 0..n {
            if mesh.constrained_nodes.contains(&node)
                || fixed_nodes.contains(&node)
                || incident_quad[node].is_empty()
                || neighbours[node].is_empty()
            {
                continue;
            }
            let mean = neighbours[node]
                .iter()
                .fold([0., 0.], |s, &j| {
                    [s[0] + mesh.nodes[j].xy[0], s[1] + mesh.nodes[j].xy[1]]
                })
                .map(|v| v / neighbours[node].len() as f64);
            let old = incident_quad[node]
                .iter()
                .map(|&i| quality(mesh.quads[i].nodes.map(|j| mesh.nodes[j].xy)))
                .collect::<Vec<_>>();
            let areas = incident_tri[node]
                .iter()
                .map(|&i| {
                    let p = mesh.elements[i].nodes.map(|j| mesh.nodes[j].xy);
                    cross(p[0], p[1], p[2])
                })
                .collect::<Vec<_>>();
            let min = |v: &[f64]| v.iter().copied().fold(1_f64, f64::min);
            let mut new = Vec::with_capacity(old.len());
            changed |= try_smoothing_step(mesh, node, mean, adaptive, |mesh| {
                let valid = incident_tri[node].iter().zip(&areas).all(|(&i, &area)| {
                    let p = mesh.elements[i].nodes.map(|j| mesh.nodes[j].xy);
                    cross(p[0], p[1], p[2]) * area.signum() > area.abs() * 0.05
                });
                new.clear();
                new.extend(
                    incident_quad[node]
                        .iter()
                        .map(|&i| quality(mesh.quads[i].nodes.map(|j| mesh.nodes[j].xy))),
                );
                valid
                    && min(&new) >= min(&old) - 1e-12
                    && new.iter().sum::<f64>() > old.iter().sum::<f64>() + 1e-8
            });
        }
        if !changed {
            break;
        }
    }
}

#[cfg(test)]
mod pairing_regression {
    use super::*;

    #[test]
    fn a_quad_fan_removes_only_a_free_center_and_keeps_its_boundary() {
        use spade::Triangulation;

        let points = [[0., 0.], [400., 0.], [400., 400.], [0., 400.], [200., 200.]];
        let raw = || super::super::mesh_backend::Raw {
            points: points.into_iter().enumerate().collect(),
            triangles: vec![[0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]],
            constraints: vec![[0, 1], [1, 2], [2, 3], [0, 3]],
            quads: vec![],
            source_nodes: Default::default(),
        };
        let mut free = raw();
        merge_four_triangle_fans(&mut free, &[], |_, area| area == 160_000.);
        assert_eq!(free.quads.len(), 1);
        assert_eq!(free.triangles.len(), 2);
        assert!(free.triangles.iter().all(|t| !t.contains(&4)));
        assert_eq!(free.constraints, raw().constraints);
        let [a, b, c, d] = free.quads[0];
        let mut mesh = test_mesh(&points[..4], &free.triangles);
        mesh.quads.push(Quad {
            id: 1,
            nodes: [a, b, c, d],
            display_triangles: [1, 2],
            diagonal: edge(a, c),
        });
        let mesh = process(
            mesh,
            Options {
                backend: Backend::SpadeFront,
                ..Options::default()
            },
        )
        .unwrap();
        assert_eq!(mesh.quads.len(), 1);

        let mut protected = raw();
        let mut cdt = spade::ConstrainedDelaunayTriangulation::<spade::Point2<f64>>::new();
        let pins = points.map(|[x, y]| cdt.insert(spade::Point2::new(x, y)).unwrap());
        merge_four_triangle_fans(&mut protected, &pins[4..], |_, _| true);
        assert!(protected.quads.is_empty());
        protected.constraints.push([1, 4]);
        merge_four_triangle_fans(&mut protected, &[], |_, _| true);
        assert!(protected.quads.is_empty());
    }

    fn test_mesh(points: &[[f64; 2]], triangles: &[[usize; 3]]) -> Mesh {
        Mesh {
            building: None,
            nodes: points
                .iter()
                .copied()
                .enumerate()
                .map(|(i, xy)| super::super::meshing::Node {
                    id: i as u64 + 1,
                    xy,
                })
                .collect(),
            elements: triangles
                .iter()
                .copied()
                .enumerate()
                .map(|(i, nodes)| super::super::meshing::Element {
                    id: i as u64 + 1,
                    nodes,
                    supports: vec![],
                })
                .collect(),
            quads: vec![],
            edges: triangles
                .iter()
                .flat_map(|&nodes| triangle_edges(nodes))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
            constrained_nodes: Default::default(),
            constrained_edges: Default::default(),
            support_boundary: Default::default(),
        }
    }

    #[test]
    fn a_smaller_smoothing_step_can_improve_a_free_node() {
        let points = [
            [0.0052, 0.3165],
            [1.3907, 0.],
            [0.506, 0.8711],
            [-0.3021, 1.6326],
            [-1.0269, 0.],
            [-0.7005, -1.4785],
            [0.4187, -0.8741],
        ];
        let mut mesh = test_mesh(
            &points,
            &[
                [0, 1, 2],
                [0, 2, 3],
                [0, 3, 4],
                [0, 4, 5],
                [0, 5, 6],
                [0, 6, 1],
            ],
        );
        mesh.constrained_nodes.extend(1..points.len());
        smooth_triangles(&mut mesh, &BTreeSet::new(), false);
        assert_eq!(mesh.nodes[0].xy, points[0]);
        smooth_triangles(&mut mesh, &BTreeSet::new(), true);
        assert_ne!(mesh.nodes[0].xy, points[0]);
        for (node, &xy) in mesh.nodes.iter().zip(&points).skip(1) {
            assert_eq!(node.xy, xy);
        }
    }

    #[test]
    fn flipping_a_free_diagonal_opens_a_new_quad_and_keeps_protected_edges() {
        let points = [
            [0., 0.],
            [2., 0.],
            [1.787, -0.295],
            [1.299, 1.01],
            [-0.082, -1.342],
        ];
        let mesh = test_mesh(&points, &[[0, 1, 3], [0, 2, 1], [0, 4, 2]]);
        let area = |mesh: &Mesh| {
            mesh.elements
                .iter()
                .map(|t| {
                    let [a, b, c] = t.nodes.map(|n| mesh.nodes[n].xy);
                    cross(a, b, c)
                })
                .sum::<f64>()
        };
        let options = Options {
            merge: true,
            ..Default::default()
        };
        assert!(process(mesh.clone(), options).unwrap().quads.is_empty());
        let options = Options {
            flip_free_diagonals: true,
            ..options
        };
        let flipped = process(mesh.clone(), options).unwrap();
        assert_eq!(flipped.quads.len(), 1);
        assert!(flipped.edges.contains(&[2, 3]));
        assert!(!flipped.edges.contains(&[0, 1]));
        assert!((area(&flipped) - area(&mesh)).abs() < 1e-10);
        let mut protected = mesh;
        protected.constrained_edges.insert([0, 1]);
        let result = process(protected, options).unwrap();
        assert!(result.edges.contains(&[0, 1]));
        assert!(!result.edges.contains(&[2, 3]));
    }

    #[test]
    fn pairing_reconsiders_an_early_square_for_two_valid_neighbours() {
        let points = [
            [0., 0.],
            [1000., 0.],
            [2000., 0.],
            [-1000., 1000.],
            [0., 1000.],
            [1000., 1000.],
        ];
        let mesh = Mesh {
            building: None,
            nodes: points
                .into_iter()
                .enumerate()
                .map(|(i, xy)| super::super::meshing::Node {
                    id: i as u64 + 1,
                    xy,
                })
                .collect(),
            elements: [[0, 1, 4], [0, 4, 3], [1, 2, 5], [1, 5, 4]]
                .into_iter()
                .enumerate()
                .map(|(i, nodes)| super::super::meshing::Element {
                    id: i as u64 + 1,
                    nodes,
                    supports: vec![],
                })
                .collect(),
            quads: vec![],
            edges: vec![],
            constrained_nodes: Default::default(),
            constrained_edges: Default::default(),
            support_boundary: Default::default(),
        };
        let result = process(
            mesh,
            Options {
                backend: Default::default(),
                merge: true,
                optimise: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(result.quads.len(), 2);
        let ids = result
            .quads
            .iter()
            .flat_map(|q| q.display_triangles)
            .collect::<BTreeSet<_>>();
        assert_eq!(ids.len(), 4);
    }
}
