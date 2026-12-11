//! Experimental rectangular-section design with continuous steel areas (N, mm, MPa).
use super::{ndm::concrete_segments, CONCRETE, STEEL};

#[cfg(test)]
#[path = "column_tests.rs"]
mod tests;

type Vector = [f64; 3];
type Matrix = [[f64; 3]; 3];
pub type Areas = [f64; 5];
const ZERO: Areas = [0.; 5];
const COMPRESSION_LIMIT: f64 = 0.0035;
const TENSION_LIMIT: f64 = 0.00015;
const STEEL_LIMIT: f64 = 0.025;
const ES: f64 = 200_000.;

#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct Layout {
    pub symmetric: bool,
    pub axis_cover_mm: f64,
    pub minimum_pitch_mm: f64,
    pub minimum_bar_mm2: f64,
    pub maximum_percent: f64,
}
impl Default for Layout {
    fn default() -> Self {
        Self {
            symmetric: true,
            axis_cover_mm: 50.,
            minimum_pitch_mm: 125.,
            minimum_bar_mm2: 50.,
            maximum_percent: 4.,
        }
    }
}
impl Layout {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub fn labels(self) -> [&'static str; 5] {
        if self.symmetric {
            ["Угловые", "Слева и справа", "Снизу и сверху", "", ""]
        } else {
            ["Угловые", "Слева", "Справа", "Снизу", "Сверху"]
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Bar {
    pub yz: [f64; 2],
    pub group: usize,
    v: Vector,
}

/// N in kN (positive in tension), My and Mz in kN·m in the member axes.
pub type Force = [f64; 3];

/// Four consistently scaled variants of one combination at one section.
#[derive(Clone, Copy, Debug)]
pub struct Demand {
    pub combination: u64,
    pub section: usize,
    pub forces: [Force; 4],
}

#[derive(Clone, Copy, Debug)]
pub struct Materials {
    pub concrete: usize,
    pub steel: usize,
    pub min_percent: f64,
    pub crack_short_mm: f64,
    pub crack_long_mm: f64,
}

#[derive(Debug)]
pub struct Outcome {
    pub groups: [usize; 5],
    pub bars: Vec<Bar>,
    pub strength: Areas,
    pub final_areas: Areas,
    pub strain_utilization: f64,
    pub strength_at: (u64, usize, bool),
    pub crack_short_mm: f64,
    pub crack_long_mm: f64,
    pub crack_utilization: f64,
    pub crack_at: (u64, usize, Option<usize>),
    pub checks: usize,
}

#[derive(Clone, Copy)]
struct Law {
    rb: f64,
    eb: f64,
    rt: f64,
    rs: f64,
    rsc: f64,
    intact: bool,
}

struct Section {
    half_yz: [f64; 2],
    bars: Vec<Bar>,
    groups: [usize; 5],
    total_min: f64,
    total_max: f64,
    bar_min: Areas,
    bar_max: Areas,
}

fn sum(values: Areas) -> f64 {
    values.into_iter().sum()
}
fn dot(a: Vector, b: Vector) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}
fn norm(a: Vector) -> f64 {
    a.into_iter().map(f64::abs).fold(0., f64::max)
}
fn diameter(area: f64) -> f64 {
    (4. * area / std::f64::consts::PI).sqrt()
}

const SQUARE: [[f64; 2]; 4] = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]];

fn v_at([y, z]: [f64; 2]) -> Vector {
    [1., -z, -y]
}

fn clip(poly: &[[f64; 2]], strain: Vector, limit: f64, sign: f64) -> Vec<[f64; 2]> {
    let mut out = Vec::with_capacity(6);
    for (&a, &b) in poly.iter().zip(poly.iter().cycle().skip(1)) {
        let u = (dot(strain, v_at(a)) - limit) * sign;
        let v = (dot(strain, v_at(b)) - limit) * sign;
        if u >= 0. {
            out.push(a);
        }
        if u.is_sign_negative() != v.is_sign_negative() && u != 0. && v != 0. {
            let t = u / (u - v);
            out.push(std::array::from_fn(|i| a[i] + t * (b[i] - a[i])));
        }
    }
    out
}

/// Integral of v vᵀ using exact degree-two moments of each triangle.
fn gram(poly: &[[f64; 2]], jacobian: f64) -> Matrix {
    let mut out = [[0.; 3]; 3];
    if let Some(&a) = poly.first() {
        for pair in poly[1..].windows(2) {
            let [b, c] = [pair[0], pair[1]];
            let scale = ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs()
                * jacobian
                / 24.;
            let v = [a, b, c].map(v_at);
            let total: Vector = std::array::from_fn(|i| v.iter().map(|row| row[i]).sum());
            for i in 0..3 {
                for j in 0..3 {
                    let products: f64 = v.iter().map(|row| row[i] * row[j]).sum();
                    out[i][j] += scale * (total[i] * total[j] + products);
                }
            }
        }
    }
    out
}

impl Law {
    fn concrete(self, e: f64) -> (f64, f64) {
        if !self.intact && e > 0. {
            return (0., 0.);
        }
        if let Some([_, _, a, b]) = concrete_segments(self.rb, self.eb, self.rt, self.intact)
            .find(|[lo, hi, _, _]| *lo <= e && e <= *hi)
        {
            (a * e + b, a)
        } else if e < 0. {
            (-self.rb, 0.)
        } else {
            (self.rt, 0.)
        }
    }

    fn steel(self, e: f64) -> (f64, f64) {
        let stress = e * ES;
        (
            stress.clamp(-self.rsc, self.rs),
            if stress > -self.rsc && stress < self.rs {
                ES
            } else {
                0.
            },
        )
    }
}

#[derive(Default)]
struct Response {
    force: Vector,
    tangent: Matrix,
    per_group: [Vector; 5],
}

#[derive(Clone, Copy)]
struct CrackBoundary {
    direction: Vector,
    magnitude: f64,
    intact: Vector,
    cracked: Vector,
}

impl Section {
    fn new(width: f64, height: f64, layout: Layout, minimum_percent: f64) -> Result<Self, String> {
        let half_yz = [width * 0.5, height * 0.5];
        let cover = layout.axis_cover_mm;
        let pitch = layout.minimum_pitch_mm;
        if half_yz
            .iter()
            .any(|d| !d.is_finite() || *d <= cover || *d > 100_000.)
            || !cover.is_finite()
            || cover <= 0.
            || !pitch.is_finite()
            || pitch <= 0.
            || !layout.minimum_bar_mm2.is_finite()
            || layout.minimum_bar_mm2 <= 0.
            || !layout.maximum_percent.is_finite()
            || !(0.1..=20.).contains(&layout.maximum_percent)
            || !minimum_percent.is_finite()
            || minimum_percent < 0.
            || minimum_percent > layout.maximum_percent
        {
            return Err("Проверьте размеры, привязку, шаг и пределы армирования".into());
        }
        let outer = half_yz.map(|r| r - cover);
        let intervals = outer.map(|r| ((2. * r + 1e-9) / pitch).floor().max(1.) as usize);
        if intervals.into_iter().max().unwrap_or(0) > 100 {
            return Err("На одной грани допускается до 99 промежуточных стержней".into());
        }
        let mut bars = Vec::new();
        let mut groups = [0; 5];
        let mut add = |yz: [f64; 2], group| {
            bars.push(Bar {
                yz,
                group,
                v: v_at([yz[0] / half_yz[0], yz[1] / half_yz[1]]),
            });
            groups[group] += 1;
        };
        for sy in [-1., 1.] {
            for sz in [-1., 1.] {
                add([sy * outer[0], sz * outer[1]], 0);
            }
        }
        for (axis, segments) in intervals.into_iter().enumerate() {
            for side in 0..2 {
                let group = if layout.symmetric {
                    2 - axis
                } else {
                    3 - 2 * axis + side
                };
                for i in 1..segments {
                    let mut yz = [0.; 2];
                    yz[axis] = outer[axis] * (2. * i as f64 - segments as f64) / segments as f64;
                    yz[1 - axis] = (2. * side as f64 - 1.) * outer[1 - axis];
                    add(yz, group);
                }
            }
        }
        let total_min = width * height * minimum_percent / 100.;
        let total_max = width * height * layout.maximum_percent / 100.;
        let mut bar_max = [f64::INFINITY; 5];
        for (i, bar) in bars.iter().enumerate() {
            let mut radius = cover;
            for (j, other) in bars.iter().enumerate() {
                if i != j {
                    radius =
                        radius.min(0.5 * (bar.yz[0] - other.yz[0]).hypot(bar.yz[1] - other.yz[1]));
                }
            }
            bar_max[bar.group] =
                bar_max[bar.group].min(std::f64::consts::PI * (radius * 0.999).powi(2));
        }
        for i in 0..5 {
            bar_max[i] = if groups[i] == 0 {
                0.
            } else {
                bar_max[i] * groups[i] as f64
            };
        }
        let bar_min = groups.map(|n| n as f64 * layout.minimum_bar_mm2);
        if (0..5).any(|i| bar_min[i] > bar_max[i])
            || sum(bar_min).max(total_min) > sum(bar_max).min(total_max)
        {
            return Err("Минимальное армирование не помещается при заданных привязках".into());
        }
        Ok(Self {
            half_yz,
            bars,
            groups,
            total_min,
            total_max,
            bar_min,
            bar_max,
        })
    }

    fn scaled(&self, [n, my, mz]: Force) -> Vector {
        [
            1000. * n,
            1e6 * my / self.half_yz[1],
            1e6 * mz / self.half_yz[0],
        ]
    }

    fn unit_area(&self, areas: Areas, bar: &Bar) -> f64 {
        areas[bar.group] / self.groups[bar.group] as f64
    }

    fn response(&self, strain: Vector, areas: Areas, law: Law) -> Response {
        let mut result = Response::default();
        let jac = self.half_yz[0] * self.half_yz[1];
        if strain[1].abs() + strain[2].abs() < 1e-14 {
            let (stress, tangent) = law.concrete(strain[0]);
            result.force[0] = 4. * jac * stress;
            result.tangent[0][0] = 4. * jac * tangent;
            result.tangent[1][1] = 4. * jac * tangent / 3.;
            result.tangent[2][2] = 4. * jac * tangent / 3.;
        } else {
            let lo = strain[0] - strain[1].abs() - strain[2].abs();
            let hi = strain[0] + strain[1].abs() + strain[2].abs();
            for [left, right, a, b] in concrete_segments(law.rb, law.eb, law.rt, law.intact) {
                if right <= lo || left >= hi {
                    continue;
                }
                let poly = clip(&clip(&SQUARE, strain, left, 1.), strain, right, -1.);
                let g = gram(&poly, jac);
                for (i, row) in g.into_iter().enumerate() {
                    result.force[i] += a * dot(row, strain) + b * row[0];
                    for (j, value) in row.into_iter().enumerate() {
                        result.tangent[i][j] += a * value;
                    }
                }
            }
        }
        for bar in &self.bars {
            let e = dot(bar.v, strain);
            let (steel, es) = law.steel(e);
            let (concrete, ec) = law.concrete(e);
            let area = self.unit_area(areas, bar);
            let per_bar = 1. / self.groups[bar.group] as f64;
            for (i, v) in bar.v.into_iter().enumerate() {
                let force = v * (steel - concrete);
                result.force[i] += area * force;
                result.per_group[bar.group][i] += per_bar * force;
                for j in 0..3 {
                    result.tangent[i][j] += area * (es - ec) * v * bar.v[j];
                }
            }
        }
        result
    }

    fn limit(&self, strain: Vector, intact: bool) -> f64 {
        let spread = strain[1].abs() + strain[2].abs();
        let tension = if intact {
            (strain[0] + spread) / TENSION_LIMIT
        } else {
            self.bars
                .iter()
                .map(|b| dot(b.v, strain) / STEEL_LIMIT)
                .fold(0., f64::max)
        };
        ((spread - strain[0]) / COMPRESSION_LIMIT)
            .max(tension)
            .max(0.)
    }

    fn equilibrium(
        &self,
        target: Vector,
        areas: Areas,
        law: Law,
        seed: Vector,
    ) -> Result<Vector, Vector> {
        if norm(target) < 1e-8 {
            return Ok([0.; 3]);
        }
        let mut strain = seed;
        let limit = self.limit(strain, law.intact);
        if limit > 1. {
            strain = strain.map(|v| v / limit);
        }
        let tolerance = 1e-7 * norm(target).max(100.);
        for _ in 0..48 {
            let response = self.response(strain, areas, law);
            let residual = std::array::from_fn(|i| target[i] - response.force[i]);
            let error = norm(residual);
            if error <= tolerance {
                return Ok(strain);
            }
            let Some(delta) = solve(response.tangent, residual) else {
                break;
            };
            let mut factor = 1.;
            let mut accepted = false;
            for _ in 0..22 {
                let next = std::array::from_fn(|i| strain[i] + factor * delta[i]);
                if self.limit(next, law.intact) <= 1. + 1e-10 {
                    let force = self.response(next, areas, law).force;
                    if norm(std::array::from_fn(|i| target[i] - force[i])) < error {
                        strain = next;
                        accepted = true;
                        break;
                    }
                }
                factor *= 0.5;
            }
            if !accepted {
                break;
            }
        }
        Err(strain)
    }

    fn width(
        &self,
        target: Vector,
        areas: Areas,
        law: Law,
        boundary: &mut Option<CrackBoundary>,
    ) -> Result<(f64, Option<usize>), ()> {
        let magnitude = norm(target);
        if magnitude < 1e-8 {
            return Ok((0., None));
        }
        let direction = target.map(|v| v / magnitude);
        let known = boundary
            .filter(|b| norm(std::array::from_fn(|i| b.direction[i] - direction[i])) < 1e-12);
        let intact = Law {
            intact: true,
            ..law
        };
        if known.is_some_and(|b| magnitude <= b.magnitude)
            || (known.is_none() && self.equilibrium(target, areas, intact, [0.; 3]).is_ok())
        {
            return Ok((0., None));
        }
        let cracked = self
            .equilibrium(target, areas, law, known.map_or([0.; 3], |b| b.cracked))
            .or_else(|_| self.equilibrium(target, areas, law, [0.; 3]))
            .map_err(|_| ())?;
        let (index, stress) = self
            .bars
            .iter()
            .enumerate()
            .map(|(i, bar)| (i, dot(bar.v, cracked) * ES))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .ok_or(())?;
        if stress <= 0. {
            return Err(());
        }
        // The cracked-service model needs an elastic tensile steel stress for the width expression.
        if stress > law.rs * (1. + 1e-8) {
            return Err(());
        }
        let at_crack = if let Some(known) = known {
            known
        } else {
            let (mut lo, mut hi, mut seed) = (0., 1., [0.; 3]);
            for _ in 0..15 {
                let mid = (lo + hi) * 0.5;
                match self.equilibrium(target.map(|v| v * mid), areas, intact, seed) {
                    Ok(state) => {
                        lo = mid;
                        seed = state;
                    }
                    Err(_) => hi = mid,
                }
            }
            // Failed intact equilibrium in compression cannot establish a tensile crack.
            if seed[0] + seed[1].abs() + seed[2].abs() < 0.995 * TENSION_LIMIT {
                return Err(());
            }
            let first = self
                .equilibrium(target.map(|v| v * lo), areas, law, cracked.map(|e| e * lo))
                .map_err(|_| ())?;
            let result = CrackBoundary {
                direction,
                magnitude: magnitude * lo,
                intact: seed,
                cracked: first,
            };
            *boundary = Some(result);
            result
        };
        let sigma_crc = (ES * dot(self.bars[index].v, at_crack.cracked)).clamp(0., law.rs);
        let psi = (1. - 0.8 * sigma_crc / stress).clamp(0.2, 1.);
        let jac = self.half_yz[0] * self.half_yz[1];
        let a_bt = gram(&clip(&SQUARE, at_crack.intact, 0., 1.), jac)[0][0];
        let tension_bars = self.bars.iter().filter(|b| dot(b.v, cracked) > 0.);
        let mut area_sum = 0.;
        let mut perimeter_proxy = 0.;
        for bar in tension_bars {
            let area = self.unit_area(areas, bar);
            area_sum += area;
            perimeter_proxy += area / diameter(area);
        }
        let equivalent_diameter = area_sum / perimeter_proxy;
        let pitch = (0.5 * a_bt / perimeter_proxy).clamp(
            (10. * equivalent_diameter).clamp(100., 400.),
            (40. * equivalent_diameter).clamp(100., 400.),
        );
        let action = if target[0] > 0. { 1.2 } else { 1. };
        Ok((0.5 * action * psi * stress / ES * pitch, Some(index)))
    }
}

fn solve(mut a: Matrix, mut b: Vector) -> Option<Vector> {
    let scale = a.iter().copied().map(norm).fold(0., f64::max);
    if scale == 0. {
        return None;
    }
    for i in 0..3 {
        let pivot = (i..3).max_by(|&u, &v| a[u][i].abs().total_cmp(&a[v][i].abs()))?;
        if a[pivot][i].abs() < scale * 1e-12 {
            return None;
        }
        a.swap(i, pivot);
        b.swap(i, pivot);
        for j in i + 1..3 {
            let ratio = a[j][i] / a[i][i];
            for k in i..3 {
                a[j][k] -= ratio * a[i][k];
            }
            b[j] -= ratio * b[i];
        }
    }
    for i in (0..3).rev() {
        for j in i + 1..3 {
            b[i] -= a[i][j] * b[j];
        }
        b[i] /= a[i][i];
    }
    b.iter().all(|v| v.is_finite()).then_some(b)
}

#[derive(Default)]
struct Strength {
    ratio: f64,
    at: (u64, usize, bool),
    influence: Areas,
}

#[derive(Default)]
struct Service {
    short: f64,
    long: f64,
    ratio: f64,
    at: (u64, usize, Option<usize>),
}

fn interpolate(a: Areas, b: Areas, fraction: f64) -> Areas {
    std::array::from_fn(|i| a[i] + fraction * (b[i] - a[i]))
}

fn reduce(lower: Areas, upper: Areas, mut passes: impl FnMut(Areas) -> bool) -> Option<Areas> {
    if passes(lower) {
        return Some(lower);
    }
    if !passes(upper) {
        return None;
    }
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..16 {
        let mid = (lo + hi) * 0.5;
        if passes(interpolate(lower, upper, mid)) {
            hi = mid;
        } else {
            lo = mid;
        }
        if (hi - lo) * (sum(upper) - sum(lower)) < 0.25 {
            break;
        }
    }
    Some(interpolate(lower, upper, hi))
}

fn refine(
    mut areas: Areas,
    lower: Areas,
    total_min: f64,
    order: [usize; 5],
    mut passes: impl FnMut(Areas) -> bool,
) -> Areas {
    for group in order {
        let mut target = areas;
        target[group] = lower[group].max(total_min - (sum(areas) - areas[group]));
        if areas[group] - target[group] > 0.25 {
            if let Some(reduced) = reduce(target, areas, &mut passes) {
                areas = reduced;
            }
        }
    }
    areas
}

pub fn design(
    width: f64,
    height: f64,
    layout: Layout,
    material: Materials,
    demands: &[Demand],
) -> Result<Outcome, String> {
    let section = Section::new(width, height, layout, material.min_percent)?;
    let &(_, rb, eb, rbser, rt) = CONCRETE
        .get(material.concrete)
        .ok_or("Класс бетона не поддерживается")?;
    let &(_, rs, rsc, rsser) = STEEL
        .get(material.steel)
        .ok_or("Класс арматуры не поддерживается")?;
    if demands.is_empty()
        || demands
            .iter()
            .flat_map(|d| d.forces.iter().flatten())
            .any(|v| !v.is_finite())
    {
        return Err("Нужны конечные усилия N, My и Mz для всех проверок".into());
    }
    if [material.crack_short_mm, material.crack_long_mm]
        .into_iter()
        .any(|x| !x.is_finite() || x <= 0.)
    {
        return Err("Предельное раскрытие трещин должно быть положительным".into());
    }
    let demands: Vec<_> = demands
        .iter()
        .map(|d| {
            (
                d.combination,
                d.section,
                d.forces.map(|f| section.scaled(f)),
            )
        })
        .collect();
    let laws = [
        Law {
            rb,
            eb,
            rt,
            rs,
            rsc,
            intact: false,
        },
        Law {
            rb: 0.9 * rb,
            eb,
            rt,
            rs,
            rsc: rs,
            intact: false,
        },
    ];
    let service_law = Law {
        rb: rbser,
        eb,
        rt,
        rs: rsser,
        rsc: rsser,
        intact: false,
    };
    let mut checks = 0;
    let strength = |a: Areas, checks: &mut usize| -> Option<Strength> {
        *checks += 1;
        let mut worst = Strength::default();
        for &(id, index, force) in &demands {
            for (variant, law) in laws.into_iter().enumerate() {
                let strain = section.equilibrium(force[variant], a, law, [0.; 3]).ok()?;
                let ratio = section.limit(strain, false);
                if ratio > worst.ratio {
                    let response = section.response(strain, a, law);
                    worst = Strength {
                        ratio,
                        at: (id, index, variant == 1),
                        influence: response.per_group.map(|effect| dot(effect, strain)),
                    };
                }
            }
        }
        Some(worst)
    };
    let service = |a: Areas, checks: &mut usize| -> Option<Service> {
        *checks += 1;
        let mut worst = Service::default();
        for &(id, index, force) in &demands {
            let mut boundary = None;
            let (full, full_bar) = section
                .width(force[2], a, service_law, &mut boundary)
                .ok()?;
            let (duration, long_bar) = if force[2] == force[3] {
                (full, full_bar)
            } else {
                section
                    .width(force[3], a, service_law, &mut boundary)
                    .ok()?
            };
            let short = full + 0.4 * duration;
            let long = 1.4 * duration;
            let ratios = [
                short / material.crack_short_mm,
                long / material.crack_long_mm,
            ];
            let ratio = ratios[0].max(ratios[1]);
            if ratio > 1. + 1e-8 {
                return None;
            }
            if ratio > worst.ratio {
                worst.at = (
                    id,
                    index,
                    if ratios[0] >= ratios[1] && full_bar.is_some() {
                        full_bar
                    } else {
                        long_bar
                    },
                );
                worst.ratio = ratio;
            }
            worst.short = worst.short.max(short);
            worst.long = worst.long.max(long);
        }
        Some(worst)
    };
    let capacities = std::array::from_fn(|i| section.bar_max[i] - section.bar_min[i]);
    let available = sum(capacities);
    let fit_total = |floor: Areas, ceiling: Areas, total: f64| {
        let span = sum(ceiling) - sum(floor);
        interpolate(
            floor,
            ceiling,
            if span > 0. {
                ((total - sum(floor)) / span).clamp(0., 1.)
            } else {
                0.
            },
        )
    };
    let base = fit_total(section.bar_min, section.bar_max, section.total_min);
    let high = fit_total(section.bar_min, section.bar_max, section.total_max);
    let mut found = reduce(base, high, |a| strength(a, &mut checks).is_some());
    if found.is_none() && available > 0. {
        // A corner- or face-biased continuous starting allocation can find a feasible
        // section even when filling all groups in the same proportion fails.
        for group in 0..5 {
            if capacities[group] == 0. {
                continue;
            }
            let mut priority = base;
            priority[group] +=
                (section.bar_max[group] - base[group]).min((section.total_max - sum(base)).max(0.));
            let upper = fit_total(priority, section.bar_max, section.total_max);
            if let Some(candidate) = reduce(base, upper, |a| strength(a, &mut checks).is_some()) {
                if found.is_none_or(|best| sum(candidate) < sum(best)) {
                    found = Some(candidate);
                }
            }
        }
    }
    let found = found.ok_or("Прочность при заданных пределах площадей не подтверждена")?;
    let mut order = [0, 1, 2, 3, 4];
    let influence = strength(found, &mut checks)
        .ok_or("Не подтверждена найденная раскладка")?
        .influence;
    order.sort_by(|&a, &b| influence[a].total_cmp(&influence[b]));
    let strength_areas = refine(found, section.bar_min, section.total_min, order, |a| {
        strength(a, &mut checks).is_some()
    });
    let checks_both =
        |a, checks: &mut usize| strength(a, checks).is_some() && service(a, checks).is_some();
    let high = fit_total(strength_areas, section.bar_max, section.total_max);
    let with_service = reduce(strength_areas, high, |a| checks_both(a, &mut checks))
        .ok_or("Ширина трещин или равновесие ПС2 при заданных площадях не подтверждены")?;
    let final_areas = refine(
        with_service,
        strength_areas,
        section.total_min,
        order,
        |a| checks_both(a, &mut checks),
    );
    let strength_result =
        strength(final_areas, &mut checks).ok_or("Итоговая прочность не подтверждена")?;
    let service_result =
        service(final_areas, &mut checks).ok_or("Итоговая проверка трещин не подтверждена")?;
    Ok(Outcome {
        groups: section.groups,
        bars: section.bars,
        strength: strength_areas,
        final_areas,
        strain_utilization: strength_result.ratio,
        strength_at: strength_result.at,
        crack_short_mm: service_result.short,
        crack_long_mm: service_result.long,
        crack_utilization: service_result.ratio,
        crack_at: service_result.at,
        checks,
    })
}
