//! Consistent uniform loads on complete member intervals outside plate material.
//! Inside a plate the shell keeps ownership. Member force recovery uses the
//! same uniform load as assembly.
use super::*;
use crate::plan_trace::loads::LoadCase;
use std::borrow::Cow;

pub(super) fn extract<'a>(
    mesh: &Mesh,
    scene: &shell::Scene,
    index: &Index,
    all: &'a [Contour],
    case: &LoadCase,
    g: f64,
) -> Result<(Cow<'a, [Contour]>, Vec<[f64; 3]>), String> {
    let mut forces = vec![[0.; 3]; scene.beams.len()];
    if scene.beams.is_empty()
        || !all.iter().any(|c| {
            c.kind == Kind::LoadLine
                && c.load
                    .as_ref()
                    .is_some_and(|d| d.case_id == case.id && !d.moment)
        })
    {
        return Ok((Cow::Borrowed(all), forces));
    }
    use rstar::{
        primitives::{GeomWithData, Line},
        RTree, AABB,
    };
    const EPS: f64 = crate::plan_trace::building_mesh::WELD_TOLERANCE_MM;
    let members = scene
        .beams
        .iter()
        .enumerate()
        .filter_map(|(i, beam)| {
            let arm = beam.rigid_arm(&scene.xyz).ok()?;
            let p = beam
                .nodes
                .map(|n| std::array::from_fn(|a| scene.xyz[n][a] + arm[a]));
            ((p[0][2] - p[1][2]).abs() < EPS).then_some(GeomWithData::new(Line::new(p[0], p[1]), i))
        })
        .collect::<Vec<_>>();
    let tree = RTree::bulk_load(members);
    let mut sources = Vec::with_capacity(all.len());
    let mut extracted = false;
    for c in all {
        let Some(data) = c
            .load
            .as_ref()
            .filter(|d| c.kind == Kind::LoadLine && d.case_id == case.id && !d.moment)
        else {
            sources.push(c.clone());
            continue;
        };
        let q = data.magnitude.in_units(ForceUnits::KiloNewton, g);
        if !q.is_finite() {
            return Err("Нечисловая нагрузка".into());
        }
        if q == 0. {
            sources.push(c.clone());
            continue;
        }
        let z = mesh
            .building
            .as_ref()
            .map_or(0., |b| b.layout.source_z(c, all));
        for [a, b] in c
            .points
            .windows(2)
            .map(|p| [p[0], p[1]])
            .chain(c.closed().then(|| [*c.points.last().unwrap(), c.points[0]]))
        {
            super::progress::check_cancel()?;
            let d = [b[0] - a[0], b[1] - a[1]];
            let length = d[0].hypot(d[1]);
            if length <= EPS {
                continue;
            }
            let bounds = AABB::from_corners(
                [a[0].min(b[0]) - EPS, a[1].min(b[1]) - EPS, z - EPS],
                [a[0].max(b[0]) + EPS, a[1].max(b[1]) + EPS, z + EPS],
            );
            let mut spans = vec![];
            for member in tree.locate_in_envelope_intersecting(&bounds) {
                let p = [member.geom().from, member.geom().to];
                if p.iter().any(|p| {
                    (p[2] - z).abs() > EPS
                        || ((p[0] - a[0]) * d[1] - (p[1] - a[1]) * d[0]).abs() / length > EPS
                }) {
                    continue;
                }
                let t =
                    p.map(|p| ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / (length * length));
                let (lo, hi) = (t[0].min(t[1]), t[0].max(t[1]));
                if hi.min(1.) - lo.max(0.) <= EPS / length {
                    continue;
                }
                let interval = [lo.max(0.), hi.min(1.)]
                    .map(|t| [d[0].mul_add(t, a[0]), d[1].mul_add(t, a[1])]);
                if on_plate(mesh, index, c, interval) {
                    continue;
                }
                if lo < -EPS / length || hi > 1. + EPS / length {
                    return Err(format!("Линейная нагрузка {} заканчивается внутри стержневого КЭ. Включите её участие в триангуляции и перестройте сетку.",c.id));
                }
                spans.push((lo.max(0.), hi.min(1.), member.data));
            }
            spans.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)));
            let mut cursor = 0_f64;
            let mut gaps = vec![];
            let world = data.direction.line_force(q, a, b);
            for (lo, hi, index) in spans {
                if lo < cursor - EPS / length {
                    continue;
                }
                if lo > cursor + EPS / length {
                    gaps.push([cursor, lo]);
                }
                for axis in 0..3 {
                    forces[index][axis] += world[axis];
                }
                extracted = true;
                cursor = cursor.max(hi);
            }
            if cursor < 1. - EPS / length {
                gaps.push([cursor, 1.]);
            }
            for [lo, hi] in gaps {
                let mut part = c.clone();
                part.points = [lo, hi]
                    .map(|t| [a[0] + t * d[0], a[1] + t * d[1]])
                    .to_vec();
                part.curves.clear();
                part.load.as_mut().unwrap().closed = false;
                sources.push(part);
            }
        }
    }
    Ok((
        if extracted {
            Cow::Owned(sources)
        } else {
            Cow::Borrowed(all)
        },
        forces,
    ))
}

fn on_plate(mesh: &Mesh, index: &Index, source: &Contour, interval: [Point; 2]) -> bool {
    let [a, b] = interval.map(|p| p.map(|v| v / 1000.));
    index
        .query(super::line_quadrature::bounds(a, b), mesh.elements.len())
        .into_iter()
        .filter(|&i| mesh.load_matches_element(source, i))
        .any(|i| {
            let points = mesh.elements[i].nodes.map(|n| mesh.nodes[n].xy);
            crate::plan_trace::intersections::clip_segment(&polygon(&points), interval)
                .into_iter()
                .any(|[u, v]| {
                    (u[0] - v[0]).hypot(u[1] - v[1])
                        > crate::plan_trace::building_mesh::WELD_TOLERANCE_MM
                })
        })
}

#[cfg(test)]
#[path = "beam_line_loads_tests.rs"]
mod tests;
