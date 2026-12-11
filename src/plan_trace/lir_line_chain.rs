//! Simplify imported uniform line loads without collapsing real loaded paths.
type P = [f64; 2];
const LENGTH_REL_TOL: f64 = 1e-6;

fn distance(a: P, b: P) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
fn properties(p: &[P]) -> (f64, P) {
    let origin = p[0];
    let mut length = 0.;
    let mut first = [0.; 2];
    for pair in p.windows(2) {
        let l = distance(pair[0], pair[1]);
        length += l;
        for i in 0..2 {
            first[i] += ((pair[0][i] - origin[i]) + (pair[1][i] - origin[i])) * 0.5 * l;
        }
    }
    (length, first.map(|v| v / length))
}
fn split(p: &[P], a: usize, b: usize, tolerance: f64) -> Option<usize> {
    if b <= a + 1 {
        return None;
    }
    let d = [p[b][0] - p[a][0], p[b][1] - p[a][1]];
    let l2 = d[0] * d[0] + d[1] * d[1];
    if l2 <= 1e-16 {
        return Some((a + b) / 2);
    }
    let mut previous_projection = 0.;
    let mut farthest = a + 1;
    let mut error2 = -1.;
    for i in a + 1..b {
        let projection = (p[i][0] - p[a][0]) * d[0] + (p[i][1] - p[a][1]) * d[1];
        if projection < 0. || projection > l2 {
            return Some(i);
        }
        if projection < previous_projection {
            return Some(i - 1);
        }
        previous_projection = projection;
        let cross = (p[i][0] - p[a][0]) * d[1] - (p[i][1] - p[a][1]) * d[0];
        if cross * cross / l2 > error2 {
            error2 = cross * cross / l2;
            farthest = i;
        }
    }
    let length = p[a..=b]
        .windows(2)
        .map(|v| distance(v[0], v[1]))
        .sum::<f64>();
    // Keep the specified intensity. Removing a real zigzag must not reduce
    // its total force, even if its vertices fit inside the geometric tolerance.
    if error2 > tolerance * tolerance || (length - l2.sqrt()).abs() > length * LENGTH_REL_TOL {
        Some(farthest)
    } else {
        None
    }
}

pub(crate) fn simplify(p: Vec<P>, closed: bool, tolerance: f64, protected: &[bool]) -> Vec<P> {
    if p.len() < 3 || protected.len() != p.len() || !tolerance.is_finite() || tolerance < 0. {
        return p;
    }
    let mut work = p.clone();
    let mut keep = protected.to_vec();
    keep[0] = true;
    if closed {
        work.push(p[0]);
        keep.push(true);
        let farthest = (1..p.len())
            .max_by(|&a, &b| distance(p[0], p[a]).total_cmp(&distance(p[0], p[b])))
            .unwrap();
        keep[farthest] = true;
    } else {
        *keep.last_mut().unwrap() = true;
    }
    let anchors = keep
        .iter()
        .enumerate()
        .filter_map(|(i, &v)| v.then_some(i))
        .collect::<Vec<_>>();
    let mut stack = anchors.windows(2).map(|v| (v[0], v[1])).collect::<Vec<_>>();
    let mut examined = 0usize;
    while let Some((a, b)) = stack.pop() {
        examined = examined.saturating_add(b - a + 1);
        if examined > work.len().saturating_mul(64) {
            // Pathological zigzags may make RDP quadratic; keep their original
            // geometry instead of stalling the import while trying to simplify.
            return p;
        }
        if let Some(i) = split(&work, a, b, tolerance) {
            keep[i] = true;
            stack.extend([(a, i), (i, b)]);
        }
    }
    let result = work
        .iter()
        .zip(keep)
        .filter_map(|(&p, keep)| keep.then_some(p))
        .collect::<Vec<_>>();
    let (old_length, old_center) = properties(&work);
    let (new_length, new_center) = properties(&result);
    if !old_length.is_finite()
        || old_length <= 0.
        || (old_length - new_length).abs() > old_length * LENGTH_REL_TOL
        || distance(old_center, new_center) > tolerance + 1e-9
        || result.len() < if closed { 4 } else { 2 }
    {
        return p;
    }
    let mut result = result;
    if closed {
        result.pop();
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn clean(p: Vec<P>, closed: bool) -> Vec<P> {
        let mask = vec![false; p.len()];
        simplify(p, closed, 1., &mask)
    }
    #[test]
    fn coordinate_noise_is_removed_but_bends_and_protected_nodes_remain() {
        let p = vec![[0., 0.], [1000., 0.001], [2000., -0.001], [3000., 0.]];
        assert_eq!(clean(p.clone(), false), vec![p[0], p[3]]);
        let result = simplify(p.clone(), false, 1., &[false, true, false, false]);
        assert!(result.contains(&p[1]));
        let p = vec![
            [0., 0.],
            [1000., 0.],
            [2000., 0.],
            [2000., 1000.],
            [2000., 2000.],
        ];
        assert_eq!(clean(p, false), vec![[0., 0.], [2000., 0.], [2000., 2000.]]);
    }
    #[test]
    fn backtracking_and_short_zigzag_do_not_lose_loaded_length() {
        for p in [
            vec![[0., 0.], [2000., 0.], [1000., 0.], [3000., 0.]],
            vec![[0., 0.], [1., 0.01], [2., 0.]],
        ] {
            assert_eq!(clean(p.clone(), false), p);
        }
    }
    #[test]
    fn error_is_bounded_against_all_original_vertices_without_accumulated_drift() {
        let p = (0..=100)
            .map(|i| [i as f64 * 100., (i * i) as f64 / 1000.])
            .collect::<Vec<_>>();
        let result = clean(p.clone(), false);
        assert!(result.len() < p.len());
        for point in p {
            let nearest = result
                .windows(2)
                .map(|s| {
                    let d = [s[1][0] - s[0][0], s[1][1] - s[0][1]];
                    let t = (((point[0] - s[0][0]) * d[0] + (point[1] - s[0][1]) * d[1])
                        / (d[0] * d[0] + d[1] * d[1]))
                        .clamp(0., 1.);
                    distance(point, [s[0][0] + t * d[0], s[0][1] + t * d[1]])
                })
                .fold(f64::INFINITY, f64::min);
            assert!(nearest <= 1.);
        }
    }
    #[test]
    fn closed_path_keeps_corners_and_closure() {
        let p = vec![
            [0., 0.],
            [1000., 0.],
            [2000., 0.],
            [2000., 1000.],
            [2000., 2000.],
            [0., 2000.],
        ];
        assert_eq!(
            clean(p, true),
            vec![[0., 0.], [2000., 0.], [2000., 2000.], [0., 2000.]]
        );
    }
}
