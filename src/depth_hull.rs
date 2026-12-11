//! Convex hull vertex indices for orthographic depth bounds.
use robust::{orient2d, orient3d, Coord, Coord3D};
use std::collections::BTreeMap;

struct Face {
    corners: [usize; 3],
    outside: Vec<usize>,
}

fn coord([x, y, z]: [f64; 3]) -> Coord3D<f64> {
    Coord3D { x, y, z }
}

fn side(points: &[[f64; 3]], face: [usize; 3], i: usize) -> f64 {
    let [a, b, c] = face.map(|j| points[j]);
    let d = points[i];
    // Grid nodes on the same coordinate plane are exactly coplanar.
    if (0..3).any(|i| a[i] == b[i] && a[i] == c[i] && a[i] == d[i]) {
        return 0.;
    }
    orient3d(coord(a), coord(b), coord(c), coord(d))
}

fn planar_point(p: [f64; 3], [x, y]: [usize; 2]) -> Coord<f64> {
    Coord { x: p[x], y: p[y] }
}

fn planar_side(points: &[[f64; 3]], [a, b, c]: [usize; 3], axes: [usize; 2]) -> f64 {
    let [a, b, c] = [a, b, c].map(|i| planar_point(points[i], axes));
    orient2d(a, b, c)
}

fn planar_hull(points: &[[f64; 3]], mut indices: Vec<usize>, axes: [usize; 2]) -> Vec<usize> {
    let [x, y] = axes;
    indices.sort_unstable_by(|&a, &b| {
        points[a][x]
            .partial_cmp(&points[b][x])
            .unwrap()
            .then_with(|| points[a][y].partial_cmp(&points[b][y]).unwrap())
    });
    indices.dedup_by(|a, b| points[*a] == points[*b]);
    if indices.len() <= 1 {
        return indices;
    }
    let mut vertices = Vec::new();
    for chain in [false, true] {
        let start = vertices.len();
        for i in 0..indices.len() {
            let next = indices[if chain { indices.len() - 1 - i } else { i }];
            while vertices.len() >= start + 2 {
                let last = vertices.len() - 1;
                if planar_side(points, [vertices[last - 1], vertices[last], next], axes) > 0. {
                    break;
                }
                vertices.pop();
            }
            vertices.push(next);
        }
        vertices.pop();
    }
    vertices
}

impl Face {
    fn new(points: &[[f64; 3]], mut corners: [usize; 3], seed: [usize; 4]) -> Option<Self> {
        // The original tetrahedron lies inside every intermediate hull.
        let interior = seed
            .into_iter()
            .map(|i| side(points, corners, i))
            .find(|&s| s.is_finite() && s != 0.)?;
        if interior > 0. {
            corners.swap(1, 2);
        }
        Some(Self {
            corners,
            outside: Vec::new(),
        })
    }
}

/// Return input indices whose convex hull equals that of the input subset.
///
/// Side tests use adaptive predicates without a geometric tolerance. For very
/// large hulls, return `None` so callers can use every point in their depth scan.
pub fn vertices(points: &[[f64; 3]], indices: &[usize]) -> Option<Vec<usize>> {
    if indices
        .iter()
        .any(|&i| points[i].iter().any(|v| !v.is_finite()))
    {
        return None;
    }
    if indices.len() < 4096 {
        return build(points, indices);
    }
    // Floors have many coplanar mesh nodes. Removing interior points from
    // each horizontal slice preserves the exact hull of the entire subset.
    let mut sorted = indices.to_vec();
    sorted.sort_unstable_by(|&a, &b| points[a][2].total_cmp(&points[b][2]));
    let mut reduced = Vec::new();
    for slice in sorted.chunk_by(|&a, &b| points[a][2] == points[b][2]) {
        if slice.len() > 8 {
            reduced.extend(planar_hull(points, slice.to_vec(), [0, 1]));
        } else {
            reduced.extend_from_slice(slice);
        }
    }
    build(points, &reduced)
}

fn build(points: &[[f64; 3]], indices: &[usize]) -> Option<Vec<usize>> {
    if indices.len() <= 1 {
        return Some(indices.to_vec());
    }
    let mut min = [indices[0]; 3];
    let mut max = min;
    for &i in indices {
        for axis in 0..3 {
            if points[i][axis] < points[min[axis]][axis] {
                min[axis] = i;
            }
            if points[i][axis] > points[max[axis]][axis] {
                max[axis] = i;
            }
        }
    }
    let widest = (0..3)
        .max_by(|&a, &b| {
            (points[max[a]][a] - points[min[a]][a])
                .total_cmp(&(points[max[b]][b] - points[min[b]][b]))
        })
        .unwrap();
    let [a, b] = [min[widest], max[widest]];
    if a == b {
        return Some(vec![a]);
    }
    let (mut area, mut c, mut axes) = (0., a, [0, 1]);
    for &i in indices {
        for projection in [[0, 1], [1, 2], [2, 0]] {
            let candidate = planar_side(points, [a, b, i], projection).abs();
            if candidate > area {
                (area, c, axes) = (candidate, i, projection);
            }
        }
    }
    if area == 0. {
        return Some(vec![a, b]);
    }
    let mut d = a;
    let mut volume = 0.;
    for &i in indices {
        let candidate = side(points, [a, b, c], i).abs();
        if candidate > volume {
            (volume, d) = (candidate, i);
        }
    }
    if volume == 0. {
        return Some(planar_hull(points, indices.to_vec(), axes));
    }

    let seed = [a, b, c, d];
    let mut faces: Vec<_> = [[a, b, c], [a, b, d], [a, c, d], [b, c, d]]
        .into_iter()
        .map(|corners| Face::new(points, corners, seed))
        .collect::<Option<_>>()?;
    for &i in indices {
        if let Some(face) = faces.iter_mut().find(|f| side(points, f.corners, i) > 0.) {
            face.outside.push(i);
        }
    }
    let mut face_checks = 0;
    while let Some(face) = faces.iter().find(|f| !f.outside.is_empty()) {
        let (eye, _) = face
            .outside
            .iter()
            .map(|&i| (i, side(points, face.corners, i)))
            .max_by(|(_, a), (_, b)| a.total_cmp(b))
            .unwrap();
        let mut horizon = BTreeMap::new();
        let mut reconsider = Vec::new();
        face_checks += faces.len();
        faces.retain_mut(|face| {
            if side(points, face.corners, eye) <= 0. {
                return true;
            }
            reconsider.append(&mut face.outside);
            let [a, b, c] = face.corners;
            for [a, b] in [[a, b], [b, c], [c, a]] {
                let edge = [a.min(b), a.max(b)];
                if horizon.remove(&edge).is_none() {
                    horizon.insert(edge, [a, b]);
                }
            }
            false
        });
        let previous_count = faces.len();
        if horizon.is_empty() {
            return None;
        }
        for [a, b] in horizon.into_values() {
            faces.push(Face::new(points, [a, b, eye], seed)?);
        }
        for i in reconsider.into_iter().filter(|&i| i != eye) {
            // Try the new faces first. An orphaned point can also face an old
            // facet if its previous conflict was assigned to a removed face.
            let (old, new) = faces.split_at_mut(previous_count);
            let face = new.iter_mut().chain(old.iter_mut()).find(|f| {
                face_checks += 1;
                side(points, f.corners, i) > 0.
            });
            if let Some(face) = face {
                face.outside.push(i);
            }
        }
        if face_checks > 8_000_000 || faces.len() > 4096 {
            return None;
        }
    }
    let mut vertices: Vec<_> = faces.into_iter().flat_map(|f| f.corners).collect();
    vertices.sort_unstable();
    vertices.dedup();
    Some(vertices)
}

#[cfg(test)]
mod tests {
    use super::vertices;

    #[test]
    fn planar_hull_discards_interior_points_and_respects_input_subset() {
        let points = [
            [0., 0., 0.],
            [4., 0., 4.],
            [4., 2., 6.],
            [0., 2., 2.],
            [2., 1., 3.],
            [4., 1., 5.],
            [200., 80., 90.],
        ];
        let mut hull = vertices(&points, &[4, 2, 5, 1, 0, 3, 4]).unwrap();
        hull.sort_unstable();
        assert_eq!(hull, [0, 1, 2, 3]);
        assert!(vertices(&points, &[]).unwrap().is_empty());
        assert_eq!(vertices(&points, &[1, 1]).unwrap(), [1]);
        let mut line = vertices(&points, &[0, 2, 4]).unwrap();
        line.sort_unstable();
        assert_eq!(line, [0, 2]);
    }

    #[test]
    fn sliced_hull_preserves_depth_extrema_of_a_grid_with_a_small_protrusion() {
        let mut points = Vec::new();
        for z in [0., 2., 4., 8.] {
            for x in 0..40 {
                for y in 0..40 {
                    points.push([f64::from(x), f64::from(y), z]);
                }
            }
        }
        // The exact hull must retain a point even when its distance from
        // a facet is much smaller than a graphics or meshing tolerance.
        points.push([17., 21., 8. + 1e-12]);
        let indices: Vec<_> = (0..points.len()).collect();
        let hull = vertices(&points, &indices).unwrap();
        assert_eq!(hull.len(), 9);
        assert!(hull.contains(&(points.len() - 1)));
        for i in 0..128 {
            let (s, c) = (f64::from(i) * 2.399_963).sin_cos();
            let z = 2. * f64::from(i) / 127. - 1.;
            let extent = |ids: &[usize]| {
                ids.iter()
                    .map(|&id| points[id][0] * c + points[id][1] * s + points[id][2] * z)
                    .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], value| {
                        [lo.min(value), hi.max(value)]
                    })
            };
            assert_eq!(extent(&indices), extent(&hull));
        }
    }
}
