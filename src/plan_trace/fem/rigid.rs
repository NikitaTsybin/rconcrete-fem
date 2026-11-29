//! Exact multipoint condensation q=T*q_reduced, with rigid-arm offsets in metres.
use std::collections::{BTreeMap, BTreeSet};
type Row = Vec<(usize, f64)>;
#[derive(Clone, Debug)]
struct Boundary {
    node: usize,
    axis: usize,
    row: Row,
}
struct Equation {
    pivot: usize,
    row: Row,
    source: usize,
    divisor: f64,
    eliminated: Vec<(usize, f64)>,
}
/// Sparse dual of the exact kinematic condensation. Internal rigid links are
/// gathered first; external BC multipliers retain their physical node/axis.
pub struct BoundaryRecovery {
    mpc: Option<Vec<Row>>,
    boundaries: Vec<Boundary>,
    direct: BTreeMap<usize, (usize, f64)>,
    equations: Vec<Equation>,
}
#[derive(Clone, Debug)]
pub struct BoundaryReaction {
    pub node: usize,
    pub force: [f64; 3],
    pub moment: [f64; 3],
}
pub struct ConstrainedProjection {
    pub rows: Vec<Row>,
    pub reactions: BoundaryRecovery,
}
pub fn projection(
    n: usize,
    xyz: &[[f64; 3]],
    rotations: &[[Row; 3]],
    groups: &[crate::plan_trace::columns::Rigid],
    fixed: &BTreeSet<usize>,
    fixed_rotations: &BTreeSet<usize>,
) -> Result<Vec<Row>, String> {
    constrained_projection(n, xyz, rotations, groups, fixed, fixed_rotations).map(|p| p.rows)
}
pub fn constrained_projection(
    n: usize,
    xyz: &[[f64; 3]],
    rotations: &[[Row; 3]],
    groups: &[crate::plan_trace::columns::Rigid],
    fixed: &BTreeSet<usize>,
    fixed_rotations: &BTreeSet<usize>,
) -> Result<ConstrainedProjection, String> {
    let mut t = (0..n).map(|i| vec![(i, 1.)]).collect::<Vec<_>>();
    let mut assigned = BTreeSet::new();
    for group in groups {
        let m = group.master;
        for &node in &group.nodes {
            if node == m {
                continue;
            }
            if !assigned.insert(node) {
                return Err("Узел принадлежит нескольким АЖТ".into());
            }
            let d = std::array::from_fn::<_, 3, _>(|a| (xyz[node][a] - xyz[m][a]) / 1000.);
            let cross = [[0., d[2], -d[1]], [-d[2], 0., d[0]], [d[1], -d[0], 0.]];
            for a in 0..3 {
                let mut row = BTreeMap::from([(3 * m + a, 1.)]);
                for axis in 0..3 {
                    for &(q, w) in &rotations[m][axis] {
                        *row.entry(q).or_default() += cross[a][axis] * w;
                    }
                }
                t[3 * node + a] = row.into_iter().filter(|(_, w)| w.abs() > 1e-14).collect();
            }
            let slave = rotations[node]
                .iter()
                .flatten()
                .map(|(q, _)| *q)
                .collect::<BTreeSet<_>>();
            for q in slave {
                let mut row = BTreeMap::new();
                for axis in 0..3 {
                    let c = rotations[node][axis]
                        .iter()
                        .filter(|(i, _)| *i == q)
                        .map(|(_, w)| *w)
                        .sum::<f64>();
                    for &(p, w) in &rotations[m][axis] {
                        *row.entry(p).or_insert(0.) += c * w;
                    }
                }
                t[q] = row.into_iter().filter(|(_, w)| w.abs() > 1e-14).collect();
            }
        }
    }

    let canonical = |row: Row| {
        let mut merged = BTreeMap::<usize, f64>::new();
        for (d, w) in row {
            *merged.entry(d).or_default() += w;
        }
        merged
            .into_iter()
            .filter(|(_, w)| w.abs() > 1e-12)
            .collect::<Row>()
    };
    let mut boundaries = vec![];
    for &d in fixed {
        if d >= 3 * xyz.len() {
            return Err("Нет узла закрепления перемещения".into());
        }
        boundaries.push(Boundary {
            node: d / 3,
            axis: d % 3,
            row: canonical(t[d].clone()),
        });
    }
    for &d in fixed_rotations {
        let row = rotations
            .get(d / 3)
            .ok_or("Нет узла закрепления поворота")?;
        boundaries.push(Boundary {
            node: d / 3,
            axis: 3 + d % 3,
            row: canonical(
                row[d % 3]
                    .iter()
                    .flat_map(|&(i, c)| t[i].iter().map(move |&(q, w)| (q, c * w)))
                    .collect(),
            ),
        });
    }
    // The common case is direct translations/rotations. Eliminate them in one
    // linear pass, rather than touching every DOF once per support equation.
    let mut direct = BTreeMap::new();
    for (i, b) in boundaries.iter().enumerate() {
        if let &[(q, w)] = b.row.as_slice() {
            direct.entry(q).or_insert((i, w));
        }
    }
    let mut equations = Vec::<Equation>::new();
    let mut pivots = BTreeMap::<usize, usize>::new();
    for (source, boundary) in boundaries.iter().enumerate() {
        let mut row = boundary
            .row
            .iter()
            .copied()
            .filter(|(q, _)| !direct.contains_key(q))
            .collect::<BTreeMap<_, _>>();
        let mut eliminated = vec![];
        // Every earlier row has already eliminated its predecessors. The next
        // incident pivot therefore advances monotonically through this DAG.
        loop {
            let previous = row.keys().filter_map(|q| pivots.get(q).copied()).min();
            let Some(j) = previous else { break };
            let equation = &equations[j];
            let c = row.remove(&equation.pivot).unwrap();
            eliminated.push((j, c));
            for &(q, w) in &equation.row {
                if q != equation.pivot {
                    *row.entry(q).or_default() -= c * w;
                }
            }
            row.retain(|_, w| w.abs() > 1e-12);
        }
        row.retain(|_, w| w.abs() > 1e-12);
        if let Some((&pivot, &divisor)) = row.iter().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        {
            for w in row.values_mut() {
                *w /= divisor;
            }
            pivots.insert(pivot, equations.len());
            equations.push(Equation {
                pivot,
                row: row.into_iter().collect(),
                source,
                divisor,
                eliminated,
            });
        }
    }
    // Resolve only the pivot dependency graph, then compose it into the MPC
    // rows once. There is no dense global Gram matrix or supports×DOFs sweep.
    let mut substitutions = BTreeMap::<usize, Row>::new();
    for equation in equations.iter().rev() {
        let mut values = BTreeMap::<usize, f64>::new();
        for &(q, w) in &equation.row {
            if q == equation.pivot || direct.contains_key(&q) {
                continue;
            }
            if let Some(row) = substitutions.get(&q) {
                for &(d, c) in row {
                    *values.entry(d).or_default() -= w * c;
                }
            } else {
                *values.entry(q).or_default() -= w;
            }
        }
        substitutions.insert(
            equation.pivot,
            values
                .into_iter()
                .filter(|(_, w)| w.abs() > 1e-12)
                .collect(),
        );
    }
    let mpc = (!groups.is_empty()).then(|| t.clone());
    for row in &mut t {
        if let &[(q, w)] = row.as_slice() {
            if direct.contains_key(&q) {
                row.clear();
                continue;
            }
            if let Some(replacement) = substitutions.get(&q) {
                *row = replacement.iter().map(|&(d, c)| (d, w * c)).collect();
            }
            continue;
        }
        let mut values = BTreeMap::<usize, f64>::new();
        for &(q, w) in row.iter() {
            if direct.contains_key(&q) {
                continue;
            }
            if let Some(replacement) = substitutions.get(&q) {
                for &(d, c) in replacement {
                    *values.entry(d).or_default() += w * c;
                }
            } else {
                *values.entry(q).or_default() += w;
            }
        }
        *row = values
            .into_iter()
            .filter(|(_, w)| w.abs() > 1e-12)
            .collect();
    }
    Ok(ConstrainedProjection {
        rows: t,
        reactions: BoundaryRecovery {
            mpc,
            boundaries,
            direct,
            equations,
        },
    })
}
impl BoundaryRecovery {
    pub fn recover(&self, residual: &[f64]) -> Vec<BoundaryReaction> {
        let original = self
            .mpc
            .as_ref()
            .map_or_else(|| residual.to_vec(), |p| gather(p, residual));
        let mut remaining = original.clone();
        let mut mu = vec![0.; self.equations.len()];
        for (j, equation) in self.equations.iter().enumerate() {
            mu[j] = remaining[equation.pivot];
            for &(q, w) in &equation.row {
                remaining[q] -= mu[j] * w;
            }
        }
        let mut lambda = vec![0.; self.boundaries.len()];
        for (j, equation) in self.equations.iter().enumerate().rev() {
            let value = mu[j] / equation.divisor;
            lambda[equation.source] += value;
            for &(previous, c) in &equation.eliminated {
                mu[previous] -= value * c;
            }
        }
        let mut direct_values = self
            .direct
            .keys()
            .map(|&q| (q, original[q]))
            .collect::<BTreeMap<_, _>>();
        for (b, &value) in self.boundaries.iter().zip(&lambda) {
            if value == 0. {
                continue;
            }
            for &(q, w) in &b.row {
                if let Some(v) = direct_values.get_mut(&q) {
                    *v -= value * w;
                }
            }
        }
        for (&q, &(source, w)) in &self.direct {
            lambda[source] = direct_values[&q] / w;
        }
        let mut nodes = BTreeMap::<usize, ([f64; 3], [f64; 3])>::new();
        for (b, value) in self.boundaries.iter().zip(lambda) {
            let (force, moment) = nodes.entry(b.node).or_default();
            if b.axis < 3 {
                force[b.axis] += value;
            } else {
                moment[b.axis - 3] += value;
            }
        }
        nodes
            .into_iter()
            .map(|(node, (force, moment))| BoundaryReaction {
                node,
                force,
                moment,
            })
            .collect()
    }
}

/// Resultant force and moment of a generalized vector by rigid-body virtual
/// work. This includes consistent moments, eccentric loads and derived spin.
pub fn wrench(xyz: &[[f64; 3]], rotations: &[[Row; 3]], force: &[f64]) -> ([f64; 3], [f64; 3]) {
    let n = 3 * xyz.len();
    let mut resultant = [0.; 3];
    let mut moment = [0.; 3];
    for (node, &point) in xyz.iter().enumerate() {
        let p = point.map(|v| v / 1000.);
        let f = std::array::from_fn::<_, 3, _>(|a| force[3 * node + a]);
        for a in 0..3 {
            resultant[a] += f[a];
        }
        moment[0] += p[1] * f[2] - p[2] * f[1];
        moment[1] += p[2] * f[0] - p[0] * f[2];
        moment[2] += p[0] * f[1] - p[1] * f[0];
        for a in 0..3 {
            for &(d, w) in &rotations[node][a] {
                if d >= n {
                    moment[a] += w * force[d];
                }
            }
        }
    }
    (resultant, moment)
}

pub fn gather(t: &[Row], f: &[f64]) -> Vec<f64> {
    let mut out = vec![0.; t.len()];
    for (row, &v) in t.iter().zip(f) {
        for &(q, w) in row {
            out[q] += v * w;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn physical_wrench(xyz: &[[f64; 3]], reactions: &[BoundaryReaction]) -> ([f64; 3], [f64; 3]) {
        let mut force = [0.; 3];
        let mut moment = [0.; 3];
        for r in reactions {
            let p = xyz[r.node].map(|v| v / 1000.);
            let cross = [
                p[1] * r.force[2] - p[2] * r.force[1],
                p[2] * r.force[0] - p[0] * r.force[2],
                p[0] * r.force[1] - p[1] * r.force[0],
            ];
            for a in 0..3 {
                force[a] += r.force[a];
                moment[a] += r.moment[a] + cross[a];
            }
        }
        (force, moment)
    }
    fn close(a: [f64; 3], b: [f64; 3]) {
        for i in 0..3 {
            assert!((a[i] - b[i]).abs() < 1e-11, "{a:?} != {b:?}");
        }
    }
    fn drill_rows() -> Vec<[Row; 3]> {
        // θz=(u1y−u0y)/2 m. It reproduces a rigid rotation of this line.
        vec![
            [vec![], vec![], vec![(1, -0.5), (4, 0.5)]],
            [vec![], vec![], vec![]],
        ]
    }
    #[test]
    fn boundary_dual_drilling_recovers_a_couple_without_false_free_node_forces() {
        let xyz = [[0., 0., 0.], [2000., 0., 0.]];
        let rotations = drill_rows();
        let p = constrained_projection(
            6,
            &xyz,
            &rotations,
            &[],
            &BTreeSet::from([0, 1, 2]),
            &BTreeSet::from([2]),
        )
        .unwrap();
        // True BC = force(2,3,4) and Mz=8 at node0. The derived rotation
        // represents the couple by raw forces −4/+4 on nodes0/1.
        let residual = [2., -1., 4., 0., 4., 0.];
        assert!(gather(&p.rows, &residual).iter().all(|r| r.abs() < 1e-12));
        let reactions = p.reactions.recover(&residual);
        assert_eq!(reactions.len(), 1);
        assert_eq!(reactions[0].node, 0);
        close(reactions[0].force, [2., 3., 4.]);
        close(reactions[0].moment, [0., 0., 8.]);
        let physical = physical_wrench(&xyz, &reactions);
        let raw = wrench(&xyz, &rotations, &residual);
        close(physical.0, raw.0);
        close(physical.1, raw.1);
        assert!(
            p.rows[0].is_empty()
                && p.rows[1].is_empty()
                && p.rows[2].is_empty()
                && p.rows[4].is_empty()
        );
    }
    #[test]
    fn boundary_dual_eliminates_internal_rigid_link_actions_before_external_recovery() {
        let xyz = [[0., 0., 0.], [1000., 0., 0.]];
        let rotations = (0..2)
            .map(|i| std::array::from_fn(|a| vec![(6 + 3 * i + a, 1.)]))
            .collect::<Vec<_>>();
        let group = crate::plan_trace::columns::Rigid {
            master: 0,
            nodes: vec![1],
        };
        let p = constrained_projection(
            12,
            &xyz,
            &rotations,
            &[group],
            &BTreeSet::from([1, 4]),
            &BTreeSet::new(),
        )
        .unwrap();
        let mut residual = vec![0.; 12];
        residual[1] = 3.;
        residual[4] = 7.;
        // Internal MPC reaction: a zero-work force pair plus master couple.
        residual[1] -= 5.;
        residual[4] += 5.;
        residual[8] -= 5.;
        assert!(gather(&p.rows, &residual).iter().all(|r| r.abs() < 1e-12));
        let reactions = p.reactions.recover(&residual);
        close(
            reactions.iter().find(|r| r.node == 0).unwrap().force,
            [0., 3., 0.],
        );
        close(
            reactions.iter().find(|r| r.node == 1).unwrap().force,
            [0., 7., 0.],
        );
        let physical = physical_wrench(&xyz, &reactions);
        let raw = wrench(&xyz, &rotations, &residual);
        close(physical.0, raw.0);
        close(physical.1, raw.1);
        close(physical.1, [0., 0., 7.]);
    }
    #[test]
    fn boundary_dual_redundant_constraints_keep_the_same_resultant() {
        let xyz = [[0., 0., 0.], [2000., 0., 0.]];
        let rotations = drill_rows();
        let p = constrained_projection(
            6,
            &xyz,
            &rotations,
            &[],
            &(0..6).collect(),
            &BTreeSet::from([2]),
        )
        .unwrap();
        let residual = [2., -1., 4., 0., 4., 0.];
        let reactions = p.reactions.recover(&residual);
        assert!(
            reactions.iter().all(|r| r.moment == [0.; 3]),
            "derived rotation is redundant after all its translations are fixed"
        );
        let physical = physical_wrench(&xyz, &reactions);
        let raw = wrench(&xyz, &rotations, &residual);
        close(physical.0, raw.0);
        close(physical.1, raw.1);
        assert!(p.rows.iter().all(Vec::is_empty));
    }
    #[test]
    fn boundary_dual_consistent_foundation_is_subtracted_at_fixed_and_free_nodes() {
        let xyz = [[0., 0., 0.], [1000., 0., 0.]];
        let rotations = vec![[vec![], vec![], vec![]]; 2];
        let p = constrained_projection(
            6,
            &xyz,
            &rotations,
            &[],
            &BTreeSet::from([2]),
            &BTreeSet::new(),
        )
        .unwrap();
        // q0z=0,q1z=−0.75; structural k=10 between nodes,
        // consistent foundation G=[[2,1],[1,2]], applied F1z=−9.
        let residual = [0., 0., 6.75, 0., 0., 0.];
        let ground = [0., 0., -0.75, 0., 0., -1.5];
        let bc = p.reactions.recover(&residual);
        assert_eq!(bc.len(), 1);
        close(bc[0].force, [0., 0., 6.75]);
        let total = bc.iter().map(|r| r.force[2]).sum::<f64>()
            - ground.iter().skip(2).step_by(3).sum::<f64>();
        assert!((total - 9.).abs() < 1e-12);
    }
}
