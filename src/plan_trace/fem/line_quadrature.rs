//! Integrate line actions on intervals bounded by the actual FE edges.
//! Geometry is in metres. Shared/collinear edges only partition the line;
//! the existing point owner still applies each quadrature force exactly once.
use super::Point;

fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
pub(super) fn bounds(a: Point, b: Point) -> [f64; 4] {
    // Match the tolerance of the existing point-owner index query.
    [
        a[0].min(b[0]) - 1e-9,
        a[1].min(b[1]) - 1e-9,
        a[0].max(b[0]) + 1e-9,
        a[1].max(b[1]) + 1e-9,
    ]
}
pub(super) fn integrate<I, P>(
    a: Point,
    b: Point,
    polygons: I,
    mut emit: impl FnMut(Point, f64) -> Result<(), String>,
) -> Result<(), String>
where
    I: IntoIterator<Item = P>,
    P: AsRef<[Point]>,
{
    quadrature_spans(a, b, polygons, |samples| {
        for (point, weight) in samples {
            emit(point, weight)?;
        }
        Ok(())
    })
}

pub(super) fn quadrature_spans<I, P>(
    a: Point,
    b: Point,
    polygons: I,
    mut emit: impl FnMut([(Point, f64); 5]) -> Result<(), String>,
) -> Result<(), String>
where
    I: IntoIterator<Item = P>,
    P: AsRef<[Point]>,
{
    // Five-point Gauss integrates edge shape functions (including cubic
    // Kirchhoff virtual work), with extra accuracy inside non-affine quads.
    const GAUSS: [(f64, f64); 5] = [
        (-0.906179845938664, 0.2369268850561891),
        (-0.5384693101056831, 0.4786286704993665),
        (0., 0.5688888888888889),
        (0.5384693101056831, 0.4786286704993665),
        (0.906179845938664, 0.2369268850561891),
    ];
    let d = sub(b, a);
    for_spans(a, b, polygons, |half, mid, length| {
        emit(GAUSS.map(|(x, w)| {
            let t = mid + half * x;
            ([a[0] + t * d[0], a[1] + t * d[1]], length * half * w)
        }))
    })
}

fn for_spans<I, P>(
    a: Point,
    b: Point,
    polygons: I,
    mut emit: impl FnMut(f64, f64, f64) -> Result<(), String>,
) -> Result<(), String>
where
    I: IntoIterator<Item = P>,
    P: AsRef<[Point]>,
{
    let d = sub(b, a);
    let length = d[0].hypot(d[1]);
    if !length.is_finite() {
        return Err("Некорректные координаты линейной нагрузки".into());
    }
    if length < 1e-14 {
        return Ok(());
    }
    let l2 = length * length;
    let mut cuts = vec![0., 1.];
    for (i, poly) in polygons.into_iter().enumerate() {
        if i % 4096 == 0 {
            super::progress::check_cancel()?;
        }
        let p = poly.as_ref();
        for j in 0..p.len() {
            let c = p[j];
            let e = sub(p[(j + 1) % p.len()], c);
            let edge_length = e[0].hypot(e[1]);
            if edge_length < 1e-14 {
                continue;
            }
            let ca = sub(c, a);
            let det = cross(d, e);
            if det.abs() > 1e-12 * length * edge_length {
                let t = cross(ca, e) / det;
                let u = cross(ca, d) / det;
                if (-1e-10..=1. + 1e-10).contains(&t) && (-1e-10..=1. + 1e-10).contains(&u) {
                    cuts.push(t.clamp(0., 1.));
                }
            } else if cross(ca, d).abs() / length <= 1e-9 {
                // A load on an FE edge must split at both edge endpoints too.
                for q in [ca, sub(p[(j + 1) % p.len()], a)] {
                    let t = (q[0] * d[0] + q[1] * d[1]) / l2;
                    if (-1e-10..=1. + 1e-10).contains(&t) {
                        cuts.push(t.clamp(0., 1.));
                    }
                }
            }
        }
        if cuts.len() > 1_000_000 {
            return Err("Слишком много пересечений линейной нагрузки с сеткой".into());
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-12);
    for (i, span) in cuts.windows(2).enumerate() {
        if i % 4096 == 0 {
            super::progress::check_cancel()?;
        }
        let half = (span[1] - span[0]) / 2.;
        let mid = (span[0] + span[1]) / 2.;
        emit(half, mid, length)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn line_traction_is_consistent_on_fine_and_irregular_edges_in_both_directions() {
        for y in [
            vec![0., 0.125, 0.25, 0.375, 0.5, 0.625, 0.75, 0.875, 1.],
            vec![0., 0.07, 0.19, 0.26, 0.59, 1.],
        ] {
            let polygons = y
                .windows(2)
                .map(|s| vec![[0., s[0]], [1., s[0]], [1., s[1]], [0., s[1]]])
                .collect::<Vec<_>>();
            for (a, b) in [([1., 0.], [1., 1.]), ([1., 1.], [1., 0.])] {
                let mut f = vec![0.; y.len()];
                integrate(a, b, polygons.iter().chain(&polygons), |p, ds| {
                    let i = y
                        .windows(2)
                        .position(|s| p[1] >= s[0] && p[1] <= s[1])
                        .unwrap();
                    let t = (p[1] - y[i]) / (y[i + 1] - y[i]);
                    f[i] += 100. * ds * (1. - t);
                    f[i + 1] += 100. * ds * t;
                    Ok(())
                })
                .unwrap();
                for i in 0..y.len() {
                    let left = if i > 0 { y[i] - y[i - 1] } else { 0. };
                    let right = if i + 1 < y.len() { y[i + 1] - y[i] } else { 0. };
                    assert!((f[i] - 50. * (left + right)).abs() < 1e-11);
                }
                assert!((f.iter().sum::<f64>() - 100.).abs() < 1e-11);
            }
        }
    }
    #[test]
    fn line_crossing_gap_preserves_covered_force_and_first_moment() {
        let domains = [
            vec![[0., 0.], [1., 0.], [1., 1.], [0., 1.]],
            vec![[2., 0.], [3., 0.], [3., 1.], [2., 1.]],
        ];
        let mut force = 0.;
        let mut moment = 0.;
        integrate([-1., 0.5], [4., 0.5], &domains, |p, ds| {
            if (0. ..=1.).contains(&p[0]) || (2. ..=3.).contains(&p[0]) {
                force += ds;
                moment += p[0] * ds;
            }
            Ok(())
        })
        .unwrap();
        assert!((force - 2.).abs() < 1e-12);
        assert!((moment - 3.).abs() < 1e-12);
    }
    #[test]
    fn oblique_line_integrates_cubic_virtual_work_and_degenerate_is_empty() {
        let polys = [
            [[0., 0.], [3., 0.], [0., 3.]],
            [[3., 0.], [3., 3.], [0., 3.]],
        ];
        let mut value = 0.;
        integrate([0., 0.], [3., 3.], polys, |p, ds| {
            value += p[0].powi(3) * ds;
            Ok(())
        })
        .unwrap();
        assert!((value - 20.25 * 2_f64.sqrt()).abs() < 1e-11);
        integrate([0., 0.], [0., 0.], polys, |_, _| {
            panic!("zero length has no load")
        })
        .unwrap();
    }
}
