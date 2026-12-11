//! Nested boundaries are material regions with voids, not individual solid walls.
//! Rectilinear sweeps recover local widths; reconstruction validates the result.
use super::*;
use mini_fem::geo::{
    algorithm::{unary_union, Validation},
    BoundingRect, Contains, Intersects,
};
use rstar::{
    primitives::{GeomWithData, Line, Rectangle},
    RTree, RTreeObject, AABB,
};

#[derive(Clone)]
struct Strip {
    axis: Axis,
    raw: f64,
    cuts: Vec<f64>,
}
impl Strip {
    fn bounds(&self, lo: f64, hi: f64) -> [f64; 4] {
        let a = self.axis;
        if a.horizontal {
            [lo, a.fixed - self.raw / 2., hi, a.fixed + self.raw / 2.]
        } else {
            [a.fixed - self.raw / 2., lo, a.fixed + self.raw / 2., hi]
        }
    }
}
fn rectangle(b: [f64; 4]) -> Polygon<f64> {
    rect(b[0], b[1], b[2], b[3]).0.remove(0)
}
fn boundary_index(p: &MultiPolygon<f64>) -> RTree<Line<Point>> {
    RTree::bulk_load(
        p.0.iter()
            .flat_map(|p| std::iter::once(p.exterior()).chain(p.interiors()))
            .flat_map(|r| r.0.windows(2))
            .map(|w| Line::new([w[0].x, w[0].y], [w[1].x, w[1].y]))
            .collect(),
    )
}
fn perimeter(p: &Polygon<f64>) -> f64 {
    std::iter::once(p.exterior())
        .chain(p.interiors())
        .flat_map(|r| r.0.windows(2))
        .map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y))
        .sum()
}

pub(super) fn recognize_available(
    rings: &[(String, Vec<Point>)],
    tol: f64,
) -> Vec<(Vec<usize>, Vec<(String, WallAxes)>)> {
    let polygons = rings
        .iter()
        .map(|(_, p)| polygon(p.clone()).0.remove(0))
        .collect::<Vec<_>>();
    let index = RTree::bulk_load(
        polygons
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                let b = p.bounding_rect()?;
                let rect = Rectangle::from_aabb(AABB::from_corners(
                    [b.min().x, b.min().y],
                    [b.max().x, b.max().y],
                ));
                Some(GeomWithData::new(rect, i))
            })
            .collect(),
    );
    let bounds = index
        .iter()
        .map(|entry| (entry.data, entry.geom().envelope()))
        .collect::<BTreeMap<_, _>>();
    let mut visited = BTreeSet::new();
    let mut found = Vec::new();
    for seed in 0..rings.len() {
        if !visited.insert(seed) {
            continue;
        }
        let mut component = vec![seed];
        let mut queue = vec![seed];
        while let Some(i) = queue.pop() {
            let Some(bounds) = bounds.get(&i) else {
                continue;
            };
            for item in index.locate_in_envelope_intersecting(bounds) {
                let j = item.data;
                if !visited.contains(&j) && polygons[i].intersects(&polygons[j]) {
                    visited.insert(j);
                    queue.push(j);
                    component.push(j);
                }
            }
        }
        component.sort_unstable();
        let input = component.iter().map(|&i| rings[i].clone()).collect();
        if let Ok(walls) = recognize_regions(input, tol) {
            found.push((component, walls));
        }
    }
    found
}

pub(super) fn recognize_regions(
    rings: Vec<(String, Vec<Point>)>,
    tol: f64,
) -> Result<Vec<(String, WallAxes)>, String> {
    let polygons: Vec<_> = rings
        .iter()
        .map(|(_, p)| {
            model::valid(p)?;
            Ok(polygon(p.clone()).0.remove(0))
        })
        .collect::<Result<_, String>>()?;
    let boxes: Vec<_> = polygons
        .iter()
        .map(|p| {
            let b = p.bounding_rect().unwrap();
            AABB::from_corners([b.min().x, b.min().y], [b.max().x, b.max().y])
        })
        .collect();
    let index = RTree::bulk_load(
        boxes
            .iter()
            .enumerate()
            .map(|(i, b)| GeomWithData::new(Rectangle::from_aabb(*b), i))
            .collect(),
    );
    let areas: Vec<_> = polygons.iter().map(Area::unsigned_area).collect();
    let mut parents = vec![None; polygons.len()];
    for i in 0..polygons.len() {
        for item in index.locate_in_envelope_intersecting(&boxes[i]) {
            let j = item.data;
            if i == j || areas[j] <= areas[i] {
                continue;
            }
            let contained = polygons[j].contains(&polygons[i]);
            if !contained && polygons[j].intersection(&polygons[i]).unsigned_area() > 1e-6 {
                return Err(format!(
                    "Габариты {} и {} пересекаются; нужны непересекающиеся границы помещений",
                    rings[i].0, rings[j].0
                ));
            }
            if contained && polygons[j].exterior().intersects(polygons[i].exterior()) {
                return Err(format!("Габарит {} касается внешней границы {}. Для сети стен нужны разделённые границы помещений",rings[i].0,rings[j].0));
            }
            if contained && parents[i].is_none_or(|old: usize| areas[j] < areas[old]) {
                parents[i] = Some(j);
            }
        }
    }
    let depth = |mut i: usize| {
        let mut d = 0;
        while let Some(p) = parents[i] {
            d += 1;
            i = p;
        }
        d
    };
    let mut result = Vec::new();
    for i in 0..rings.len() {
        if depth(i) % 2 != 0 {
            continue;
        }
        let children: Vec<_> = (0..rings.len())
            .filter(|&j| parents[j] == Some(i))
            .collect();
        if children.is_empty() {
            let axes = recognize(rings[i].1.clone(), tol)
                .map_err(|e| format!("Габарит {}: {e}", rings[i].0))?;
            result.push((rings[i].0.clone(), axes));
        } else {
            let p = Polygon::new(
                polygons[i].exterior().clone(),
                children
                    .iter()
                    .map(|&j| polygons[j].exterior().clone())
                    .collect(),
            );
            if !p.is_valid() {
                return Err(format!(
                    "Габарит {}: пересекающиеся или повреждённые границы помещений",
                    rings[i].0
                ));
            }
            for wall in
                recognize_network(&p, tol).map_err(|e| format!("Сеть {}: {e}", rings[i].0))?
            {
                result.push((
                    format!("{}:network:{:.0}", rings[i].0, wall.thickness),
                    wall,
                ));
            }
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(b: [f64; 4]) -> Vec<Point> {
        vec![[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]]
    }
    fn frame(xs: &[(f64, f64)], ys: &[(f64, f64)]) -> Vec<(String, Vec<Point>)> {
        let mut result = vec![("outer".into(), ring([0., 0., 8000., 6000.]))];
        let cells = |lo, hi, parts: &[(f64, f64)]| {
            let mut out = Vec::new();
            let mut start = lo;
            for &(p, width) in parts {
                out.push((start, p));
                start = p + width;
            }
            out.push((start, hi));
            out
        };
        for (x0, x1) in cells(400., 7750., xs) {
            for (y0, y1) in cells(200., 5700., ys) {
                result.push((format!("room{}", result.len()), ring([x0, y0, x1, y1])));
            }
        }
        result
    }
    fn transformed(rings: Vec<(String, Vec<Point>)>, angle: f64) -> Vec<(String, Vec<Point>)> {
        let (s, c) = angle.sin_cos();
        rings
            .into_iter()
            .rev()
            .enumerate()
            .map(|(i, (key, p))| {
                let mut p: Vec<_> = p
                    .into_iter()
                    .map(|p| [10000. + c * p[0] - s * p[1], -20000. + s * p[0] + c * p[1]])
                    .collect();
                if i % 2 == 0 {
                    p.reverse();
                }
                (key, p)
            })
            .collect()
    }
    #[test]
    fn unequal_nested_frames_recover_four_widths_and_connected_corner_axes() {
        let result = recognize_regions(frame(&[], &[]), 1.).unwrap();
        assert_eq!(
            result
                .iter()
                .map(|(_, w)| w.thickness as u32)
                .collect::<BTreeSet<_>>(),
            BTreeSet::from([200, 250, 300, 400])
        );
        let lines: Vec<_> = result.iter().flat_map(|(_, w)| &w.lines).collect();
        assert_eq!(lines.len(), 4);
        for corner in [[200., 100.], [7875., 100.], [7875., 5850.], [200., 5850.]] {
            assert_eq!(
                lines
                    .iter()
                    .filter(|l| l.iter().any(|p| length(sub(*p, corner)) < 1e-6))
                    .count(),
                2
            );
        }
    }
    #[test]
    fn partitions_share_axis_vertices_without_splitting_longitudinal_walls() {
        for (xs, ys, count) in [
            (vec![(4000., 150.)], vec![], 5),
            (vec![(2800., 150.), (5400., 220.)], vec![], 6),
            (vec![(4000., 150.)], vec![(3000., 180.)], 6),
        ] {
            for angle in [0., 0.37, -0.6, std::f64::consts::FRAC_PI_2] {
                let result = recognize_regions(transformed(frame(&xs, &ys), angle), 1.).unwrap();
                let lines: Vec<_> = result.iter().flat_map(|(_, w)| &w.lines).collect();
                assert_eq!(lines.len(), count, "angle={angle}");
                for line in &lines {
                    for p in [line.first().unwrap(), line.last().unwrap()] {
                        assert!(
                            lines
                                .iter()
                                .filter(|l| l.iter().any(|q| length(sub(*q, *p)) < 1e-6))
                                .count()
                                >= 2
                        );
                    }
                }
                if !ys.is_empty() {
                    assert_eq!(lines.iter().filter(|l| l.len() == 3).count(), 6);
                }
            }
        }
    }
    #[test]
    fn material_islands_and_disconnected_buildings_are_not_rooms_or_extra_thick_walls() {
        let mut rings = frame(&[], &[]);
        rings.push(("island".into(), ring([2000., 2000., 2200., 4000.])));
        rings.push(("separate".into(), ring([10000., 0., 10250., 3000.])));
        let walls = recognize_regions(rings, 1.).unwrap();
        assert_eq!(walls.iter().map(|(_, w)| w.lines.len()).sum::<usize>(), 6);
        assert!(walls
            .iter()
            .any(|(key, w)| key == "island" && w.thickness == 200.));
        assert!(walls
            .iter()
            .any(|(key, w)| key == "separate" && w.thickness == 250.));
    }
    #[test]
    fn fractional_wall_widths_round_to_millimetres_without_filling_rooms() {
        let rings = vec![
            ("outer".into(), ring([0., 0., 8000., 6000.])),
            ("room".into(), ring([399.7, 199.7, 7749.7, 5700.3])),
        ];
        let walls = recognize_regions(rings, 1.).unwrap();
        assert_eq!(
            walls
                .iter()
                .map(|(_, w)| w.thickness as u32)
                .collect::<BTreeSet<_>>(),
            BTreeSet::from([200, 250, 300, 400])
        );
        assert_eq!(walls.iter().map(|(_, w)| w.lines.len()).sum::<usize>(), 4);
    }
    #[test]
    fn intersecting_touching_or_diagonal_room_boundaries_fail_instead_of_filling_rooms() {
        let outer = ("outer".into(), ring([0., 0., 8000., 6000.]));
        for holes in [
            vec![ring([0., 200., 7750., 5700.])],
            vec![ring([-100., 200., 7750., 5700.])],
            vec![
                ring([400., 200., 5000., 5700.]),
                ring([4500., 200., 7750., 5700.]),
            ],
            vec![vec![
                [400., 200.],
                [7750., 200.],
                [7700., 5700.],
                [400., 5700.],
            ]],
        ] {
            let mut rings = vec![outer.clone()];
            rings.extend(
                holes
                    .into_iter()
                    .enumerate()
                    .map(|(i, p)| (format!("room{i}"), p)),
            );
            assert!(recognize_regions(rings, 1.).is_err());
        }
    }
}

fn levels(values: impl Iterator<Item = f64>, tol: f64) -> Vec<f64> {
    let mut values: Vec<_> = values.collect();
    values.sort_by(f64::total_cmp);
    let mut groups: Vec<Vec<f64>> = Vec::new();
    for x in values {
        if groups.last().is_some_and(|g| x - g[0] <= tol) {
            groups.last_mut().unwrap().push(x);
        } else {
            groups.push(vec![x]);
        }
    }
    groups
        .into_iter()
        .map(|g| g.iter().sum::<f64>() / g.len() as f64)
        .collect()
}
fn nearest(x: f64, values: &[f64]) -> usize {
    let hi = values.partition_point(|v| *v < x).min(values.len() - 1);
    if hi > 0 && (x - values[hi - 1]).abs() < (x - values[hi]).abs() {
        hi - 1
    } else {
        hi
    }
}

/// Full material intervals in each coordinate band. Ring winding is irrelevant.
fn sweep(
    rings: &[Vec<[usize; 2]>],
    grid: &[Vec<f64>; 2],
    horizontal: bool,
) -> Result<Vec<Strip>, String> {
    let across = usize::from(horizontal);
    let along = 1 - across;
    let mut events = vec![Vec::new(); grid[along].len()];
    for ring in rings {
        for i in 0..ring.len() {
            let a = ring[i];
            let b = ring[(i + 1) % ring.len()];
            if a[across] == b[across] && a[along] != b[along] {
                events[a[along].min(b[along])].push((a[across], 1));
                events[a[along].max(b[along])].push((a[across], -1));
            }
        }
    }
    let mut active = BTreeMap::<usize, i32>::new();
    let mut running = BTreeMap::<(usize, usize), (f64, f64)>::new();
    let mut strips = Vec::new();
    let emit = |key: (usize, usize), span: (f64, f64)| Strip {
        axis: Axis {
            horizontal,
            fixed: (grid[across][key.0] + grid[across][key.1]) / 2.,
            lo: span.0,
            hi: span.1,
        },
        raw: grid[across][key.1] - grid[across][key.0],
        cuts: Vec::new(),
    };
    for band in 0..grid[along].len() - 1 {
        for &(x, delta) in &events[band] {
            *active.entry(x).or_default() += delta;
        }
        active.retain(|_, v| *v != 0);
        let crosses: Vec<_> = active
            .iter()
            .filter(|(_, v)| **v % 2 != 0)
            .map(|(&x, _)| x)
            .collect();
        if crosses.len() % 2 != 0 {
            return Err("Не удалось замкнуть границы области стен".into());
        }
        let mut next = BTreeMap::new();
        for w in crosses.chunks_exact(2) {
            let key = (w[0], w[1]);
            let lo = running.remove(&key).map_or(grid[along][band], |s| s.0);
            next.insert(key, (lo, grid[along][band + 1]));
        }
        strips.extend(running.into_iter().map(|(k, v)| emit(k, v)));
        running = next;
        if strips.len() + running.len() > 80_000 {
            return Err("Слишком сложная сеть стен; разделите входную геометрию".into());
        }
    }
    strips.extend(running.into_iter().map(|(k, v)| emit(k, v)));
    Ok(strips)
}

fn solid_gap(
    b: [f64; 4],
    domain: &MultiPolygon<f64>,
    edges: &RTree<Line<Point>>,
    eps: f64,
) -> bool {
    if !domain.contains(&mini_fem::geo::Point::new(
        (b[0] + b[2]) / 2.,
        (b[1] + b[3]) / 2.,
    )) {
        return false;
    }
    if b[2] - b[0] <= 2. * eps || b[3] - b[1] <= 2. * eps {
        return true;
    }
    // No boundary may enter the gap's interior; coincident faces are allowed.
    let inner = AABB::from_corners([b[0] + eps, b[1] + eps], [b[2] - eps, b[3] - eps]);
    edges
        .locate_in_envelope_intersecting(&inner)
        .next()
        .is_none()
}
fn merge_strips(
    strips: Vec<Strip>,
    domain: &MultiPolygon<f64>,
    edges: &RTree<Line<Point>>,
    eps: f64,
) -> Vec<Strip> {
    let mut groups = BTreeMap::<(bool, u64, u64), Vec<Strip>>::new();
    for s in strips {
        groups
            .entry((s.axis.horizontal, s.axis.fixed.to_bits(), s.raw.to_bits()))
            .or_default()
            .push(s);
    }
    let mut result = Vec::new();
    for (_, mut group) in groups {
        group.sort_by(|a, b| a.axis.lo.total_cmp(&b.axis.lo));
        let mut current: Option<Strip> = None;
        for s in group {
            if let Some(a) = &mut current {
                if s.axis.lo <= a.axis.hi + eps
                    || solid_gap(a.bounds(a.axis.hi, s.axis.lo), domain, edges, eps)
                {
                    a.axis.hi = a.axis.hi.max(s.axis.hi);
                    continue;
                }
                result.push(current.take().unwrap());
            }
            current = Some(s);
        }
        result.extend(current);
    }
    result
}
fn root(groups: &mut [usize], i: usize) -> usize {
    if groups[i] != i {
        groups[i] = root(groups, groups[i]);
    }
    groups[i]
}
fn validate_connectivity(strips: &[Strip], eps: f64) -> Result<(), String> {
    let index = RTree::bulk_load(
        strips
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let a = s.axis.point(s.axis.lo);
                let b = s.axis.point(s.axis.hi);
                GeomWithData::new(
                    Rectangle::from_aabb(AABB::from_corners(
                        [a[0].min(b[0]) - eps, a[1].min(b[1]) - eps],
                        [a[0].max(b[0]) + eps, a[1].max(b[1]) + eps],
                    )),
                    i,
                )
            })
            .collect(),
    );
    let mut groups: Vec<_> = (0..strips.len()).collect();
    for (i, a) in strips.iter().enumerate() {
        let p = a.axis.point(a.axis.lo);
        let q = a.axis.point(a.axis.hi);
        let envelope = AABB::from_corners(
            [p[0].min(q[0]) - eps, p[1].min(q[1]) - eps],
            [p[0].max(q[0]) + eps, p[1].max(q[1]) + eps],
        );
        for entry in index.locate_in_envelope_intersecting(&envelope) {
            let j = entry.data;
            if j <= i {
                continue;
            }
            let b = &strips[j];
            let intersects = if a.axis.horizontal == b.axis.horizontal {
                if (a.axis.fixed - b.axis.fixed).abs() > eps {
                    false
                } else {
                    let overlap = a.axis.hi.min(b.axis.hi) - a.axis.lo.max(b.axis.lo);
                    if overlap > eps && (a.raw - b.raw).abs() > eps {
                        return Err("Неоднозначное наложение стен разной толщины".into());
                    }
                    overlap >= -eps
                }
            } else {
                let (h, v) = if a.axis.horizontal {
                    (a.axis, b.axis)
                } else {
                    (b.axis, a.axis)
                };
                let p = [v.fixed, h.fixed];
                h.contains(p, eps) && v.contains(p, eps)
            };
            if intersects {
                let a = root(&mut groups, i);
                let b = root(&mut groups, j);
                groups[a] = b;
            }
        }
    }
    let first = root(&mut groups, 0);
    if (1..strips.len()).any(|i| root(&mut groups, i) != first) {
        return Err(
            "Не удалось состыковать оси общей области стен; разделите неоднозначные участки".into(),
        );
    }
    Ok(())
}

fn validate_reconstruction(
    original: &MultiPolygon<f64>,
    restored: &MultiPolygon<f64>,
    tol: f64,
) -> Result<(), String> {
    let eps = 2. * tol + 0.51;
    let difference = original.xor(restored).unsigned_area();
    let boundary_length: f64 = original.0.iter().map(perimeter).sum();
    if difference > eps * boundary_length {
        return Err(format!(
            "Восстановленные стены не совпадают с исходной областью: {difference:.1} мм²"
        ));
    }
    for p in &original.0 {
        for hole in p.interiors() {
            let hole = Polygon::new(hole.clone(), vec![]);
            let allowed = (eps * perimeter(&hole)).min(hole.unsigned_area() * 0.01);
            if restored
                .intersection(&MultiPolygon(vec![hole]))
                .unsigned_area()
                > allowed
            {
                return Err("Восстановленные стены заходят внутрь помещения".into());
            }
        }
    }
    for (source, target) in [(original, restored), (restored, original)] {
        let edges = boundary_index(target);
        for ring in source
            .0
            .iter()
            .flat_map(|p| std::iter::once(p.exterior()).chain(p.interiors()))
        {
            for w in ring.0.windows(2) {
                for p in [
                    [w[0].x, w[0].y],
                    [(w[0].x + w[1].x) / 2., (w[0].y + w[1].y) / 2.],
                ] {
                    if edges.locate_within_distance(p, eps * eps).next().is_none() {
                        return Err(
                            "Граница восстановленных стен отличается от исходного габарита".into(),
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

fn recognize_network(source: &Polygon<f64>, tol: f64) -> Result<Vec<WallAxes>, String> {
    let ring_points: Vec<Vec<Point>> = std::iter::once(source.exterior())
        .chain(source.interiors())
        .map(|r| {
            let mut p: Vec<_> = r.0.iter().map(|p| [p.x, p.y]).collect();
            if p.first() == p.last() {
                p.pop();
            }
            p
        })
        .collect();
    if ring_points.iter().map(Vec::len).sum::<usize>() > 40_000 {
        return Err("Слишком много вершин общей области стен".into());
    }
    let origin = ring_points[0][0];
    let outer = &ring_points[0];
    let i = (0..outer.len())
        .max_by(|&a, &b| {
            length(sub(outer[(a + 1) % outer.len()], outer[a]))
                .total_cmp(&length(sub(outer[(b + 1) % outer.len()], outer[b])))
        })
        .unwrap();
    let d = sub(outer[(i + 1) % outer.len()], outer[i]);
    let angle = d[1].atan2(d[0]).rem_euclid(std::f64::consts::FRAC_PI_2);
    let (s, c) = angle.sin_cos();
    let local: Vec<Vec<Point>> = ring_points
        .iter()
        .map(|r| {
            r.iter()
                .map(|p| {
                    let d = sub(*p, origin);
                    [c * d[0] + s * d[1], -s * d[0] + c * d[1]]
                })
                .collect()
        })
        .collect();
    for ring in &local {
        for i in 0..ring.len() {
            let d = sub(ring[(i + 1) % ring.len()], ring[i]);
            if d[0].abs() > tol && d[1].abs() > tol {
                return Err(
                    "Сеть стен должна иметь прямоугольные повороты; общий поворот допускается"
                        .into(),
                );
            }
        }
    }
    let grid = [
        levels(local.iter().flatten().map(|p| p[0]), tol),
        levels(local.iter().flatten().map(|p| p[1]), tol),
    ];
    if grid.iter().any(|g| g.len() < 2) {
        return Err("Вырожденная область стен".into());
    }
    let rings: Vec<Vec<[usize; 2]>> = local
        .iter()
        .map(|r| {
            r.iter()
                .map(|p| [nearest(p[0], &grid[0]), nearest(p[1], &grid[1])])
                .collect()
        })
        .collect();
    let normalized: Vec<_> = rings
        .iter()
        .map(|r| {
            LineString::from(
                r.iter()
                    .map(|p| [grid[0][p[0]], grid[1][p[1]]])
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    let domain = MultiPolygon(vec![Polygon::new(
        normalized[0].clone(),
        normalized[1..].to_vec(),
    )]);
    if !domain.0[0].is_valid() {
        return Err(
            "После сшивки координат границы помещений пересекаются; уменьшите допуск".into(),
        );
    }
    let boundary = boundary_index(&domain);
    let eps = (tol * 0.001).max(1e-7);
    let mut strips = sweep(&rings, &grid, false)?;
    strips.extend(sweep(&rings, &grid, true)?);
    let mut strips = merge_strips(strips, &domain, &boundary, eps);
    strips.retain(|a| a.axis.hi - a.axis.lo > a.raw + eps);
    if strips.is_empty() {
        return Err("Не найдены протяжённые полосы стен между границами помещений".into());
    }
    if strips.len() > LIMIT {
        return Err("Слишком много участков сети стен".into());
    }
    if strips
        .iter()
        .any(|s| s.raw.round() < 1. || s.raw.round() > 100000.)
    {
        return Err("Толщина сети стен вне допустимого диапазона".into());
    }
    let max_half = strips.iter().map(|a| a.raw / 2.).fold(0., f64::max) + tol;
    let vertical = RTree::bulk_load(
        strips
            .iter()
            .enumerate()
            .filter(|(_, a)| !a.axis.horizontal)
            .map(|(i, a)| {
                GeomWithData::new(
                    Rectangle::from_aabb(AABB::from_corners(
                        [a.axis.fixed, a.axis.lo - max_half],
                        [a.axis.fixed, a.axis.hi + max_half],
                    )),
                    i,
                )
            })
            .collect(),
    );
    let original_axes = strips.clone();
    let mut patches = Vec::new();
    for (i, h) in original_axes
        .iter()
        .enumerate()
        .filter(|(_, s)| s.axis.horizontal)
    {
        let query = AABB::from_corners(
            [h.axis.lo - max_half, h.axis.fixed],
            [h.axis.hi + max_half, h.axis.fixed],
        );
        for entry in vertical.locate_in_envelope_intersecting(&query) {
            let j = entry.data;
            let v = &original_axes[j];
            let p = [v.axis.fixed, h.axis.fixed];
            if !h.axis.contains(p, v.raw / 2. + tol)
                || !v.axis.contains(p, h.raw / 2. + tol)
                || !domain.contains(&mini_fem::geo::Point::new(p[0], p[1]))
            {
                continue;
            }
            strips[i].axis.lo = strips[i].axis.lo.min(p[0]);
            strips[i].axis.hi = strips[i].axis.hi.max(p[0]);
            strips[i].cuts.push(p[0]);
            strips[j].axis.lo = strips[j].axis.lo.min(p[1]);
            strips[j].axis.hi = strips[j].axis.hi.max(p[1]);
            strips[j].cuts.push(p[1]);
            let vx = v.raw.round() / 2.;
            let hy = h.raw.round() / 2.;
            patches.push(rectangle([p[0] - vx, p[1] - hy, p[0] + vx, p[1] + hy]));
        }
    }
    validate_connectivity(&strips, eps)?;
    patches.extend(strips.iter().map(|a| {
        let mut rounded = a.clone();
        rounded.raw = rounded.raw.round();
        rectangle(rounded.bounds(a.axis.lo, a.axis.hi))
    }));
    let restored = unary_union(&patches);
    let raw: Vec<_> = local.iter().map(|r| LineString::from(r.clone())).collect();
    let original = MultiPolygon(vec![Polygon::new(raw[0].clone(), raw[1..].to_vec())]);
    validate_reconstruction(&original, &restored, tol)?;
    strips.sort_by(|a, b| {
        a.raw
            .round()
            .total_cmp(&b.raw.round())
            .then(a.axis.horizontal.cmp(&b.axis.horizontal))
            .then(a.axis.fixed.total_cmp(&b.axis.fixed))
            .then(a.axis.lo.total_cmp(&b.axis.lo))
    });
    let mut grouped = BTreeMap::<u64, Vec<Vec<Point>>>::new();
    for mut strip in strips {
        strip.cuts.extend([strip.axis.lo, strip.axis.hi]);
        strip.cuts.sort_by(f64::total_cmp);
        strip.cuts.dedup_by(|a, b| (*a - *b).abs() <= eps);
        let points = strip
            .cuts
            .into_iter()
            .map(|t| strip.axis.point(t))
            .map(|p| {
                [
                    origin[0] + c * p[0] - s * p[1],
                    origin[1] + s * p[0] + c * p[1],
                ]
            })
            .collect();
        grouped
            .entry(strip.raw.round() as u64)
            .or_default()
            .push(points);
    }
    Ok(grouped
        .into_iter()
        .map(|(t, lines)| WallAxes {
            thickness: t as f64,
            lines,
        })
        .collect())
}
