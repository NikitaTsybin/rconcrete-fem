//! Planar CAD edits. Circular arcs stay analytic; sampled points are only caches.
use super::*;
const EPS: f64 = 1e-7;
fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}
fn mul(a: Point, s: f64) -> Point {
    [a[0] * s, a[1] * s]
}
fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn norm(a: Point) -> f64 {
    a[0].hypot(a[1])
}
fn unit(a: Point) -> Result<Point, String> {
    let n = norm(a);
    if n < EPS {
        Err("Нулевой сегмент".into())
    } else {
        Ok(mul(a, 1. / n))
    }
}
pub(super) fn path(c: &Contour) -> Vec<Curve> {
    let mut curves = if c.curves.is_empty() {
        contour_reuse::curves(&c.points, c.closed())
    } else {
        c.curves.clone()
    };
    if c.closed() && !curves.is_empty() {
        let a = curves[0].endpoints().0;
        let b = curves.last().unwrap().endpoints().1;
        if a != b {
            curves.push(Curve::Line(b, a));
        }
    }
    curves
}
pub(super) fn set_path(c: &mut Contour, curves: Vec<Curve>) -> Result<(), String> {
    if curves.is_empty() {
        return Err("Пустая геометрия".into());
    }
    if c.curves.is_empty() && curves.iter().all(|s| matches!(s, Curve::Line(..))) {
        c.points = curves.iter().map(|s| s.endpoints().0).collect();
        if !c.closed() {
            c.points.push(curves.last().unwrap().endpoints().1);
        }
    } else {
        c.curves = curves;
    }
    c.rebuild()
}
pub(super) fn reverse(c: &mut Contour) {
    c.points.reverse();
    c.curves.reverse();
    c.curves.iter_mut().for_each(contour_reuse::reverse);
    if let Some(z) = &mut c.placement.beam_z_mm {
        z.reverse();
    }
    if c.kind == Kind::Beam {
        c.column_angle = -c.column_angle;
        c.placement.rigid_yz_mm[0] = -c.placement.rigid_yz_mm[0];
    }
    if let Some(load) = &mut c.load {
        if load.direction == crate::plan_trace::loads::Direction::NormalXoy {
            load.magnitude.value = -load.magnitude.value;
        }
    }
}
fn intersection(a: Point, b: Point, c: Point, d: Point) -> Result<Point, String> {
    let u = sub(b, a);
    let v = sub(d, c);
    let den = cross(u, v);
    if den.abs() < 1e-10 * norm(u) * norm(v) {
        return Err("Линии параллельны или совпадают".into());
    }
    Ok(add(a, mul(u, cross(sub(c, a), v) / den)))
}
fn arc(c: &Curve) -> Result<(Point, f64, f64), String> {
    let Curve::Arc([a, b, c]) = c else {
        return Err("Ожидается дуга окружности".into());
    };
    let u = sub(*b, *a);
    let v = sub(*c, *a);
    let den = 2. * cross(u, v);
    if den.abs() < EPS {
        return Err("Вырожденная дуга".into());
    }
    let center = add(
        *a,
        [
            (dot(u, u) * v[1] - dot(v, v) * u[1]) / den,
            (u[0] * dot(v, v) - v[0] * dot(u, u)) / den,
        ],
    );
    Ok((center, norm(sub(*a, center)), cross(u, v).signum()))
}
fn replace_ends(curve: &Curve, a: Point, b: Point) -> Result<Curve, String> {
    match curve {
        Curve::Line(..) => Ok(Curve::Line(a, b)),
        Curve::Arc(_) => {
            let (o, r, sign) = arc(curve)?;
            let start = (a[1] - o[1]).atan2(a[0] - o[0]);
            let end = (b[1] - o[1]).atan2(b[0] - o[0]);
            let sweep = ((end - start) * sign).rem_euclid(std::f64::consts::TAU);
            if sweep < EPS {
                return Err("Дуга схлопнулась при смещении".into());
            }
            let middle = start + sign * sweep * 0.5;
            Ok(Curve::Arc([
                a,
                add(o, [r * middle.cos(), r * middle.sin()]),
                b,
            ]))
        }
        _ => Err("Смещение поддерживает отрезки, дуги и окружности".into()),
    }
}
fn shifted(curve: &Curve, d: f64) -> Result<Curve, String> {
    match curve {
        Curve::Line(a, b) => {
            let u = unit(sub(*b, *a))?;
            let delta = [-u[1] * d, u[0] * d];
            Ok(Curve::Line(add(*a, delta), add(*b, delta)))
        }
        Curve::Arc(points) => {
            let (o, r, s) = arc(curve)?;
            let next = r - s * d;
            if next <= EPS {
                return Err("Расстояние смещения схлопывает дугу".into());
            }
            Ok(Curve::Arc(points.map(|p| add(o, mul(sub(p, o), next / r)))))
        }
        _ => Err(
            "Смещение поддерживает отрезки, дуги и окружности; эллипсы и сплайны пока недоступны"
                .into(),
        ),
    }
}
fn line_circle(a: Point, b: Point, o: Point, r: f64) -> Vec<Point> {
    let v = sub(b, a);
    let delta = sub(a, o);
    let vv = dot(v, v);
    let t = -dot(v, delta) / vv;
    let h2 = (r * r - dot(delta, delta)) / vv + t * t;
    if h2 < -EPS {
        return vec![];
    }
    let h = h2.max(0.).sqrt();
    vec![add(a, mul(v, t - h)), add(a, mul(v, t + h))]
}
fn joins(a: &Curve, b: &Curve) -> Result<Vec<Point>, String> {
    match (a, b) {
        (Curve::Line(a, b), Curve::Line(c, d)) => Ok(vec![intersection(*a, *b, *c, *d)?]),
        (Curve::Line(a, b), other) | (other, Curve::Line(a, b)) => {
            let (o, r, _) = arc(other)?;
            Ok(line_circle(*a, *b, o, r))
        }
        _ => {
            let (o, r, _) = arc(a)?;
            let (p, s, _) = arc(b)?;
            let v = sub(p, o);
            let d = norm(v);
            if d < EPS {
                return Ok(vec![]);
            }
            let x = (r * r - s * s + d * d) / (2. * d);
            let h2 = r * r - x * x;
            if h2 < -EPS {
                return Ok(vec![]);
            }
            let u = mul(v, 1. / d);
            let base = add(o, mul(u, x));
            let n = mul([-u[1], u[0]], h2.max(0.).sqrt());
            Ok(vec![add(base, n), sub(base, n)])
        }
    }
}
/// Positive distance is left of the oriented path, as selected by the cursor.
pub(super) fn offset(c: &Contour, d: f64) -> Result<Contour, String> {
    if !d.is_finite() || d.abs() < EPS || d.abs() > 1e6 {
        return Err("Задайте расстояние смещения от 0 до 1000000 мм".into());
    }
    let mut out = c.clone();
    if let [Curve::Ellipse([o, a, b])] = c.curves.as_slice() {
        let u = sub(*a, *o);
        let v = sub(*b, *o);
        let r = norm(u);
        if (r - norm(v)).abs() > EPS * r.max(1.) || dot(u, v).abs() > EPS * r * r {
            return Err("Смещение эллипса пока недоступно".into());
        }
        let next = r - cross(u, v).signum() * d;
        if next <= EPS {
            return Err("Смещение схлопывает окружность".into());
        }
        out.curves = vec![Curve::Ellipse([
            *o,
            add(*o, mul(u, next / r)),
            add(*o, mul(v, next / r)),
        ])];
        out.rebuild()?;
        return Ok(out);
    }
    let original = path(c);
    let mut curves = original
        .iter()
        .map(|s| shifted(s, d))
        .collect::<Result<Vec<_>, _>>()?;
    if curves.is_empty() {
        return Err("Нет сегментов для смещения".into());
    }
    let mut starts = curves.iter().map(|s| s.endpoints().0).collect::<Vec<_>>();
    let mut ends = curves.iter().map(|s| s.endpoints().1).collect::<Vec<_>>();
    for i in 0..if c.closed() {
        curves.len()
    } else {
        curves.len() - 1
    } {
        let j = (i + 1) % curves.len();
        let near = mul(add(ends[i], starts[j]), 0.5);
        let joint = if norm(sub(ends[i], starts[j])) < EPS {
            near
        } else {
            joins(&curves[i], &curves[j])?
                .into_iter()
                .min_by(|a, b| norm(sub(*a, near)).total_cmp(&norm(sub(*b, near))))
                .ok_or("Смещённые сегменты не имеют общего стыка")?
        };
        if norm(sub(joint, original[i].endpoints().1)) > d.abs() * 1000. + 1e-3 {
            return Err("Слишком острый угол для смещения".into());
        }
        ends[i] = joint;
        starts[j] = joint;
    }
    for i in 0..curves.len() {
        curves[i] = replace_ends(&curves[i], starts[i], ends[i])?;
    }
    // Offset must not silently reverse a collapsed straight side.
    for (old, new) in original.iter().zip(&curves) {
        if let (Curve::Line(a, b), Curve::Line(p, q)) = (old, new) {
            if dot(sub(*b, *a), sub(*q, *p)) <= EPS {
                return Err("Расстояние смещения схлопывает один из сегментов".into());
            }
        }
    }
    set_path(&mut out, curves)?;
    Ok(out)
}
fn joint_at_start(c: &Contour, index: usize, pick: Point, i: Point) -> Result<bool, String> {
    let curves = path(c);
    if curves.len() > 1 {
        if index == 0 {
            return Ok(true);
        }
        if index + 1 == curves.len() {
            return Ok(false);
        }
        return Err("Для объединения выберите крайний прямой сегмент объекта".into());
    }
    let (a, b) = curves[0].endpoints();
    let direction = sub(pick, i);
    // Keep the end on the selected side of the intersection.
    let keep_b = if norm(direction) > EPS {
        dot(sub(b, i), direction) > dot(sub(a, i), direction)
    } else {
        norm(sub(b, i)) > norm(sub(a, i))
    };
    Ok(keep_b)
}
fn set_terminal(c: &mut Contour, start: bool, p: Point) -> Result<(), String> {
    let mut curves = path(c);
    let index = if start { 0 } else { curves.len() - 1 };
    let (a, b) = curves[index].endpoints();
    curves[index] = Curve::Line(if start { p } else { a }, if start { b } else { p });
    set_path(c, curves)
}
pub(super) fn fillet(
    a: &Contour,
    ia: usize,
    pa: Point,
    b: &Contour,
    ib: usize,
    pb: Point,
    r: f64,
) -> Result<(Contour, Contour, bool), String> {
    if !r.is_finite() || !(0. ..=1e6).contains(&r) {
        return Err("Радиус должен быть от 0 до 1000000 мм".into());
    }
    if a.closed() || b.closed() {
        return Err("Сопряжение объединяет два незамкнутых объекта".into());
    }
    let ca = path(a);
    let cb = path(b);
    let (Some(Curve::Line(a0, a1)), Some(Curve::Line(b0, b1))) = (ca.get(ia), cb.get(ib)) else {
        return Err("Выберите прямые сегменты".into());
    };
    let intersection = intersection(*a0, *a1, *b0, *b1)?;
    let sa = joint_at_start(a, ia, pa, intersection)?;
    let sb = joint_at_start(b, ib, pb, intersection)?;
    let ka = if sa { *a1 } else { *a0 };
    let kb = if sb { *b1 } else { *b0 };
    let u = unit(sub(ka, intersection))?;
    let v = unit(sub(kb, intersection))?;
    let angle = dot(u, v).clamp(-1., 1.).acos();
    if angle < 1e-8 || std::f64::consts::PI - angle < 1e-8 {
        return Err("Линии параллельны или совпадают".into());
    }
    let t = if r == 0. { 0. } else { r / (angle * 0.5).tan() };
    if t + EPS >= norm(sub(ka, intersection)) || t + EPS >= norm(sub(kb, intersection)) {
        return Err("Радиус не помещается на выбранных сегментах".into());
    }
    let ta = add(intersection, mul(u, t));
    let tb = add(intersection, mul(v, t));
    let mut a = a.clone();
    let mut b = b.clone();
    set_terminal(&mut a, sa, ta)?;
    set_terminal(&mut b, sb, tb)?;
    let prepend = sa;
    if sa == sb {
        reverse(&mut b);
    }
    if r > 0. {
        if a.is_free_beam() || b.is_free_beam() {
            return Err("Для дугового сопряжения задайте балкам привязку к этажу; свободные балки поддерживают прямые сегменты".into());
        }
        let center = add(intersection, mul(unit(add(u, v))?, r / (angle * 0.5).sin()));
        let middle = add(center, mul(unit(add(sub(ta, center), sub(tb, center)))?, r));
        let left = if prepend { &mut b } else { &mut a };
        let mut curves = path(left);
        curves.push(if prepend {
            Curve::Arc([tb, middle, ta])
        } else {
            Curve::Arc([ta, middle, tb])
        });
        // A new analytic arc must be authoritative even for a polygonal input.
        left.curves = curves;
        left.rebuild()?;
    }
    Ok((a, b, prepend))
}

/// Join two sides of one path, optionally replacing the existing arc between them.
pub(super) fn fillet_corner(c: &Contour, ia: usize, ib: usize, r: f64) -> Result<Contour, String> {
    if !r.is_finite() || !(0. ..=1e6).contains(&r) {
        return Err("Радиус должен быть от 0 до 1000000 мм".into());
    }
    if c.is_free_beam() && r > 0. {
        return Err("Для дугового сопряжения задайте балке привязку к этажу".into());
    }
    let curves = path(c);
    if ia == ib
        || !matches!(curves.get(ia), Some(Curve::Line(..)))
        || !matches!(curves.get(ib), Some(Curve::Line(..)))
    {
        return Err("Выберите две разные прямые стороны".into());
    }
    let next = |i: usize| {
        if i + 1 < curves.len() {
            Some(i + 1)
        } else if c.closed() {
            Some(0)
        } else {
            None
        }
    };
    let follows = |a: usize, b: usize| {
        next(a).is_some_and(|k| k == b || matches!(curves[k], Curve::Arc(_)) && next(k) == Some(b))
    };
    let (i, j) = match (follows(ia, ib), follows(ib, ia)) {
        (true, false) => (ia, ib),
        (false, true) => (ib, ia),
        (true, true) => {
            return Err(
                "Между сторонами два возможных сопряжения; разделите неоднозначный участок".into(),
            )
        }
        _ => {
            return Err(
                "Выберите соседние прямые стороны или две стороны с одной дугой между ними".into(),
            )
        }
    };
    let (Curve::Line(a, p), Curve::Line(q, b)) = (&curves[i], &curves[j]) else {
        unreachable!()
    };
    let bridge = next(i).filter(|k| *k != j);
    let joint = intersection(*a, *p, *q, *b)?;
    if dot(sub(joint, *a), sub(*p, *a)) <= EPS || dot(sub(*b, joint), sub(*b, *q)) <= EPS {
        return Err("Пересечение требует развернуть выбранную сторону".into());
    }
    if r == 0. && bridge.is_none() && norm(sub(joint, *p)) <= EPS && norm(sub(joint, *q)) <= EPS {
        return Ok(c.clone()); // Already a sharp corner: do not create a spurious Undo.
    }
    let u = unit(sub(*a, joint))?;
    let v = unit(sub(*b, joint))?;
    let angle = dot(u, v).clamp(-1., 1.).acos();
    if angle < 1e-8 || std::f64::consts::PI - angle < 1e-8 {
        return Err("Выбранные стороны параллельны или совпадают".into());
    }
    let t = if r == 0. { 0. } else { r / (angle * 0.5).tan() };
    if t + EPS >= norm(sub(*a, joint)) || t + EPS >= norm(sub(*b, joint)) {
        return Err("Радиус не помещается на выбранных сторонах".into());
    }
    let ta = add(joint, mul(u, t));
    let tb = add(joint, mul(v, t));
    let new_arc = if r > 0. {
        let center = add(joint, mul(unit(add(u, v))?, r / (angle * 0.5).sin()));
        let middle = add(center, mul(unit(add(sub(ta, center), sub(tb, center)))?, r));
        Some(Curve::Arc([ta, middle, tb]))
    } else {
        None
    };
    let mut out = c.clone();
    let mut rounded = Vec::with_capacity(curves.len() + 1);
    for (k, curve) in curves.iter().enumerate() {
        if k == i {
            rounded.push(Curve::Line(*a, ta));
            rounded.extend(new_arc.clone());
        } else if k == j {
            rounded.push(Curve::Line(tb, *b));
        } else if Some(k) != bridge {
            rounded.push(curve.clone());
        }
    }
    set_path(&mut out, rounded)?;
    Ok(out)
}

pub(super) fn split(c: &Contour) -> Result<Vec<Contour>, String> {
    let curves = path(c);
    if curves.len() < 2 {
        return Err("Для разбиения нужны хотя бы два сегмента".into());
    }
    curves
        .into_iter()
        .enumerate()
        .map(|(i, curve)| {
            let mut p = c.clone();
            p.support_open = true;
            if let Some(load) = &mut p.load {
                load.closed = false;
            }
            if let Some(z) = &mut p.placement.beam_z_mm {
                *z = vec![z[i], z[(i + 1) % z.len()]];
            }
            p.points = vec![curve.endpoints().0, curve.endpoints().1];
            p.curves = if matches!(curve, Curve::Line(..)) && c.curves.is_empty() {
                vec![]
            } else {
                vec![curve]
            };
            p.rebuild()?;
            Ok(p)
        })
        .collect()
}
