use super::*;

/// Partition a rectangle along orthogonal contacts before meshing each panel.
/// A cut may meet the outer boundary only at an already allocated node: adding
/// a new outer vertex here would leave the adjoining wall or slab nonconforming.
pub(super) fn rectangular_contact_grid(
    g: &Group,
    domain: &MultiPolygon<f64>,
    fragments: &[[P; 2]],
    pins: &[P],
    step: f64,
    output: &mut Faces,
) -> bool {
    let Some(bounds) = rectangular_axes(domain, &[], []) else {
        return false;
    };
    let [x0, x1] = [bounds[0][0], bounds[0][1]];
    let [z0, z1] = [bounds[2][0], bounds[2][1]];
    let on_outer = |p: P| {
        (p[0] - x0).abs() < GRID_EPS
            || (p[0] - x1).abs() < GRID_EPS
            || (p[1] - z0).abs() < GRID_EPS
            || (p[1] - z1).abs() < GRID_EPS
    };
    let outer_edges = fragments
        .iter()
        .copied()
        .filter(|e| {
            (0..2).any(|a| {
                let limits = if a == 0 { [x0, x1] } else { [z0, z1] };
                limits
                    .iter()
                    .any(|v| e.iter().all(|p| (p[a] - v).abs() < GRID_EPS))
            })
        })
        .collect::<Vec<_>>();
    let Some(outer) = rectangular_axes(
        domain,
        &outer_edges,
        pins.iter().copied().filter(|&p| on_outer(p)),
    ) else {
        return false;
    };
    // Diagonal contacts require the general constrained triangulator.
    if fragments
        .iter()
        .any(|e| (0..2).all(|a| (e[0][a] - e[1][a]).abs() >= GRID_EPS))
    {
        return false;
    }
    let has = |chain: &[f64], value: f64| chain.iter().any(|v| (v - value).abs() < GRID_EPS);
    let can_cut = |a: usize, value: f64| {
        let [lo, hi] = if a == 0 { [x0, x1] } else { [z0, z1] };
        let sides = if a == 0 { [0, 1] } else { [2, 3] };
        value > lo + GRID_EPS
            && value < hi - GRID_EPS
            && sides.into_iter().all(|i| has(&outer[i], value))
    };
    let mut cuts: [Vec<f64>; 2] = [vec![], vec![]];
    for &p in pins.iter().filter(|&&p| !on_outer(p)) {
        if can_cut(0, p[0]) {
            cuts[0].push(p[0]);
        } else if can_cut(1, p[1]) {
            cuts[1].push(p[1]);
        } else {
            return false;
        }
    }
    for e in fragments {
        for a in 0..2 {
            if (e[0][a] - e[1][a]).abs() < GRID_EPS && can_cut(a, e[0][a]) {
                cuts[a].push(e[0][a]);
            }
        }
    }
    for chain in &mut cuts {
        chain.sort_by(f64::total_cmp);
        chain.dedup_by(|a, b| (*a - *b).abs() < GRID_EPS);
    }
    if cuts.iter().all(Vec::is_empty)
        || (cuts[0].len() + 1)
            .saturating_mul(cuts[1].len() + 1)
            .saturating_mul(fragments.len().saturating_add(pins.len()))
            > crate::plan_trace::limits::MAX_ELEMENTS.saturating_mul(8)
    {
        return false;
    }
    let mut lines = fragments.to_vec();
    for a in 0..2 {
        let b = 1 - a;
        let limits = if b == 0 { [x0, x1] } else { [z0, z1] };
        for &cut in &cuts[a] {
            let mut stops = limits.to_vec();
            stops.extend(cuts[b].iter().copied());
            stops.extend(
                pins.iter()
                    .filter(|p| (p[a] - cut).abs() < GRID_EPS)
                    .map(|p| p[b]),
            );
            for e in fragments {
                if (e[0][a] - e[1][a]).abs() < GRID_EPS {
                    if (e[0][a] - cut).abs() < GRID_EPS {
                        stops.extend(e.iter().map(|p| p[b]));
                    }
                } else if cut >= e[0][a].min(e[1][a]) - GRID_EPS
                    && cut <= e[0][a].max(e[1][a]) + GRID_EPS
                {
                    stops.push(e[0][b]);
                }
            }
            stops.sort_by(f64::total_cmp);
            stops.dedup_by(|a, b| (*a - *b).abs() < GRID_EPS);
            for pair in stops.windows(2) {
                let count = ((pair[1] - pair[0]) / step).ceil().max(1.) as usize;
                if lines.len().saturating_add(count) > crate::plan_trace::limits::MAX_ELEMENTS {
                    return false;
                }
                let at = |i: usize| {
                    let v = if i == count {
                        pair[1]
                    } else {
                        pair[0] + (pair[1] - pair[0]) * i as f64 / count as f64
                    };
                    if a == 0 {
                        [cut, v]
                    } else {
                        [v, cut]
                    }
                };
                lines.extend((0..count).map(|i| [at(i), at(i + 1)]));
            }
        }
    }
    let axes = [
        std::iter::once(x0)
            .chain(cuts[0].iter().copied())
            .chain([x1])
            .collect::<Vec<_>>(),
        std::iter::once(z0)
            .chain(cuts[1].iter().copied())
            .chain([z1])
            .collect::<Vec<_>>(),
    ];
    let (tri_start, quad_start) = (output.triangles.len(), output.quads.len());
    for x in axes[0].windows(2) {
        for z in axes[1].windows(2) {
            let inside = |p: P| {
                p[0] >= x[0] - GRID_EPS
                    && p[0] <= x[1] + GRID_EPS
                    && p[1] >= z[0] - GRID_EPS
                    && p[1] <= z[1] + GRID_EPS
            };
            let fragments = lines
                .iter()
                .filter_map(|&e| {
                    if (0..2).any(|a| {
                        let limits = if a == 0 { x } else { z };
                        e[0][a].max(e[1][a]) < limits[0] - GRID_EPS
                            || e[0][a].min(e[1][a]) > limits[1] + GRID_EPS
                    }) {
                        return None;
                    }
                    let clip = |p: P| [p[0].clamp(x[0], x[1]), p[1].clamp(z[0], z[1])];
                    let e = e.map(clip);
                    ((e[0][0] - e[1][0]).hypot(e[0][1] - e[1][1]) > GRID_EPS).then_some(e)
                })
                .collect::<Vec<_>>();
            let cell = MultiPolygon(vec![Polygon::new(
                ring(&[[x[0], z[0]], [x[1], z[0]], [x[1], z[1]], [x[0], z[1]]]),
                vec![],
            )]);
            let valid = rectangular_axes(
                &cell,
                &fragments,
                pins.iter().copied().filter(|&p| inside(p)),
            )
            .is_some_and(|chains| rectangular_grid(g, &chains, output));
            if !valid {
                output.triangles.truncate(tri_start);
                output.quads.truncate(quad_start);
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rectangle() -> MultiPolygon<f64> {
        MultiPolygon(vec![Polygon::new(
            ring(&[[0., 0.], [2000., 0.], [2000., 2000.], [0., 2000.]]),
            vec![],
        )])
    }
    fn boundary() -> Vec<[P; 2]> {
        let mut edges = vec![];
        for k in 0..4 {
            let (a, b) = (k as f64 * 500., (k + 1) as f64 * 500.);
            edges.extend([
                [[a, 0.], [b, 0.]],
                [[a, 2000.], [b, 2000.]],
                [[0., a], [0., b]],
                [[2000., a], [2000., b]],
            ]);
        }
        edges
    }
    fn group() -> Group {
        Group {
            id: 1,
            origin: [0., 0.],
            axis: [1., 0.],
            patches: vec![],
        }
    }
    fn assert_conforming(faces: &Faces, original_boundary: &[[P; 2]]) {
        let mut edges = BTreeMap::new();
        for face in faces
            .quads
            .iter()
            .map(|(_, q)| q.as_slice())
            .chain(faces.triangles.iter().map(|(_, t)| t.as_slice()))
        {
            for i in 0..face.len() {
                let mut key = [face[i], face[(i + 1) % face.len()]]
                    .map(|p| [(p[0] * 1e4).round() as i64, (p[2] * 1e4).round() as i64]);
                key.sort();
                *edges.entry(key).or_insert(0) += 1;
            }
        }
        let expected = original_boundary
            .iter()
            .map(|e| {
                let mut e = e.map(|p| p.map(|v| (v * 1e4).round() as i64));
                e.sort();
                e
            })
            .collect::<BTreeSet<_>>();
        assert_eq!(
            edges
                .iter()
                .filter_map(|(e, &count)| (count == 1).then_some(*e))
                .collect::<BTreeSet<_>>(),
            expected
        );
        assert!(edges.values().all(|&count| count == 1 || count == 2));
    }

    #[test]
    fn orthogonal_contacts_and_internal_stations_preserve_the_boundary() {
        let boundary = boundary();
        let mut edges = boundary.clone();
        edges.push([[0., 1000.], [2000., 1000.]]);
        let pins = [[500., 700.], [500., 1300.], [500., 1000.]];
        let mut out = Faces::default();
        assert!(rectangular_contact_grid(
            &group(),
            &rectangle(),
            &edges,
            &pins,
            500.,
            &mut out
        ));
        assert_conforming(&out, &boundary);
        for p in pins {
            assert!(out
                .quads
                .iter()
                .flat_map(|(_, q)| q.iter())
                .chain(out.triangles.iter().flat_map(|(_, t)| t.iter()))
                .any(|v| (v[0] - p[0]).abs() < GRID_EPS && (v[2] - p[1]).abs() < GRID_EPS));
        }
    }

    #[test]
    fn unsupported_contacts_fall_back_without_partial_faces_or_new_boundary_nodes() {
        let mut out = Faces::default();
        let mut edges = boundary();
        assert!(!rectangular_contact_grid(
            &group(),
            &rectangle(),
            &edges,
            &[[700., 800.]],
            500.,
            &mut out
        ));
        edges.push([[500., 0.], [1500., 2000.]]);
        assert!(!rectangular_contact_grid(
            &group(),
            &rectangle(),
            &edges,
            &[],
            500.,
            &mut out
        ));
        assert!(out.triangles.is_empty() && out.quads.is_empty());
    }
}
