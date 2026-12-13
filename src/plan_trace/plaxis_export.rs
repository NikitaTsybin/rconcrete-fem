//! Append-only PLAXIS Input commands; latest-object references avoid generated names.
#[path = "plaxis_cut.rs"]
mod cut;
#[path = "plaxis_line_loads.rs"]
mod line_loads;
#[path = "plaxis_python.rs"]
mod python;
#[path = "plaxis_rigid.rs"]
mod rigid;
#[path = "plaxis_transfer.rs"]
mod transfer;
use super::*;
#[cfg(target_arch = "wasm32")]
use crate::plan_trace::platform::dialog as rfd;
use crate::plan_trace::{loads, stiffness};
use line_loads::LineLoads;
use mini_fem::geo::{
    Area, BooleanOps, BoundingRect, Intersects, LineString, MapCoords, MultiPolygon, Polygon,
    RemoveRepeatedPoints,
};
use rigid::RigidExport;
use std::fmt::Write;
struct Export {
    text: String,
    surfaces: usize,
    lines: usize,
    loads: usize,
}

#[derive(Clone, Copy)]
enum SurfaceEncoding {
    Commands,
    Project,
}

enum ExportTarget {
    #[cfg(test)]
    Commands,
    Python,
    Project,
}

fn polygon(points: &[Point]) -> Polygon<f64> {
    let mut ring = points.iter().map(|p| (p[0], p[1])).collect::<Vec<_>>();
    if let Some(first) = ring.first().copied() {
        if ring.last() != Some(&first) {
            ring.push(first);
        }
    }
    Polygon::new(LineString::from(ring), vec![])
}
fn points(ring: &LineString<f64>) -> Vec<Point> {
    let mut out = ring.0.iter().map(|p| [p.x, p.y]).collect::<Vec<_>>();
    if out.len() > 1 && out.first() == out.last() {
        out.pop();
    }
    out
}
fn shared_edge(a: &Polygon<f64>, b: &Polygon<f64>) -> bool {
    a.exterior().0.windows(2).any(|p| {
        b.exterior()
            .0
            .windows(2)
            .any(|q| p[0] == q[1] && p[1] == q[0])
    })
}
fn slab_area(slab: &Contour, all: &[Contour]) -> Result<MultiPolygon<f64>, String> {
    let mut area = MultiPolygon(vec![polygon(&slab.points)]);
    for hole in all
        .iter()
        .filter(|c| c.active_hole() && c.parent == Some(slab.id))
    {
        model::validate_candidate(all, hole).map_err(|e| format!("Отверстие {}: {e}", hole.id))?;
        area = area.difference(&polygon(&hole.points));
    }
    Ok(area)
}
fn partition_triangles(poly: &Polygon<f64>) -> Result<Vec<[Point; 3]>, String> {
    let triangles = model::polygon_triangles(poly);
    let expected = poly.unsigned_area();
    let actual = triangles.iter().map(|t| geometry::area(t)).sum::<f64>();
    if (actual - expected).abs() <= expected.max(1.) * 1e-10 {
        return Ok(triangles);
    }
    // Ear clipping can bridge the wrong rings when several holes touch at
    // vertices. A constrained triangulation preserves those shared vertices
    // and every boundary; keep only faces inside the original material.
    model::constrained_polygon_triangles(poly)
}
fn surface_parts(
    area: MultiPolygon<f64>,
    id: u64,
    encoding: SurfaceEncoding,
) -> Result<Vec<Polygon<f64>>, String> {
    if matches!(encoding, SurfaceEncoding::Project) {
        return Ok(area.0);
    }
    if area.0.is_empty() {
        return Ok(vec![]);
    }
    let expected = area.unsigned_area();
    let mut result = vec![];
    for poly in area.0 {
        if poly.interiors().is_empty() {
            result.push(poly);
            continue;
        }
        // Boolean output already assigns every hole to its exterior. Do not
        // infer nesting again from a point on a potentially touching boundary.
        let triangles = partition_triangles(&poly)?;
        let mut parts = triangles.iter().map(|p| polygon(p)).collect::<Vec<_>>();
        // Join adjacent geometric pieces while keeping every hole empty. These
        // are contour partitions, independent of the user's finite-element mesh.
        loop {
            let mut joined = false;
            'pairs: for i in 0..parts.len() {
                for j in i + 1..parts.len() {
                    if !shared_edge(&parts[i], &parts[j]) {
                        continue;
                    }
                    let merged = parts[i].union(&parts[j]);
                    let before = parts[i].unsigned_area() + parts[j].unsigned_area();
                    if merged.0.len() == 1
                        && merged.0[0].interiors().is_empty()
                        && merged.0[0].exterior().0.len() <= 256
                        // Boolean operations quantize coordinates. In narrow
                        // gaps a proposed union can close a hole or lose area.
                        // Keep the original pieces instead of accepting it.
                        && (merged.unsigned_area() - before).abs() <= before.max(1.) * 1e-10
                    {
                        parts[i] = merged.0.into_iter().next().unwrap();
                        parts.remove(j);
                        joined = true;
                        break 'pairs;
                    }
                }
            }
            if !joined {
                break;
            }
        }
        result.extend(parts);
    }
    let actual = result.iter().map(Area::unsigned_area).sum::<f64>();
    if expected <= 0. || (actual - expected).abs() > expected.abs().max(1.) * 1e-8 {
        return Err(format!(
            "Область {}: не удалось сохранить площадь и отверстия при разбиении: {:.9} вместо {:.9} м²",
            id, actual / 1e6, expected / 1e6
        ));
    }
    Ok(result)
}

fn surface_command(
    text: &mut String,
    part: &Polygon<f64>,
    z: f64,
    intensity: Option<[f64; 3]>,
) -> Result<(), String> {
    let vertices = |ring| {
        points(ring)
            .into_iter()
            .map(|[x, y]| [x, y, z])
            .collect::<Vec<_>>()
    };
    if part.interiors().is_empty() {
        let outer = vertices(part.exterior());
        return match intensity {
            Some(q) => load_command(text, "_surface", &outer, q, [0.; 3]),
            None => command(text, "_surface", &outer),
        };
    }
    // Private input for the direct project writer. Each ring is in metres.
    let rings = std::iter::once(part.exterior())
        .chain(part.interiors())
        .map(|ring| {
            vertices(ring)
                .into_iter()
                .map(|p| p.map(|value| value / 1000.))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    if rings.iter().flatten().flatten().any(|v| !v.is_finite()) {
        return Err("Нечисловые координаты экспортируемого объекта".into());
    }
    match intensity {
        Some(q) => writeln!(text, "_surfload_rings {}", serde_json::json!([rings, q])),
        None => writeln!(text, "_surface_rings {}", serde_json::json!(rings)),
    }
    .unwrap();
    Ok(())
}

fn command(text: &mut String, name: &str, p: &[[f64; 3]]) -> Result<(), String> {
    if p.iter().flatten().any(|v| !v.is_finite()) {
        return Err("Нечисловые координаты экспортируемого объекта".into());
    }
    let mut vertices = p.to_vec();
    if name == "_surface" {
        let start = (0..vertices.len())
            .find(|&i| {
                let [a, b, c] = [
                    vertices[i],
                    vertices[(i + 1) % vertices.len()],
                    vertices[(i + 2) % vertices.len()],
                ];
                let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
                let cross = [
                    u[1] * v[2] - u[2] * v[1],
                    u[2] * v[0] - u[0] * v[2],
                    u[0] * v[1] - u[1] * v[0],
                ];
                cross.iter().map(|x| x * x).sum::<f64>() > 1e-12
            })
            .ok_or("Вырожденная поверхность для Plaxis")?;
        vertices.rotate_left(start);
    }
    text.push_str(name);
    for p in &vertices {
        for v in p {
            write!(text, " {:.9}", v / 1000.).unwrap();
        }
    }
    text.push('\n');
    Ok(())
}
fn load_properties(text: &mut String, names: [&str; 3], values: [f64; 3], explicit_z: bool) {
    for (i, (name, value)) in names.into_iter().zip(values).enumerate() {
        if value != 0. || i == 2 && explicit_z {
            write!(text, " \"{name}\" {value:.9}").unwrap();
        }
    }
}

fn line_properties(text: &mut String, force: [f64; 3]) {
    load_properties(text, ["qx_start", "qy_start", "qz_start"], force, true);
    load_properties(text, ["qx_end", "qy_end", "qz_end"], force, true);
}

fn load_command(
    text: &mut String,
    geometry: &str,
    p: &[[f64; 3]],
    force: [f64; 3],
    moment: [f64; 3],
) -> Result<(), String> {
    // Native feature constructors accept coordinates and properties together.
    // Keep validation/plane ordering identical to standalone geometry commands,
    // but avoid extra round trips and a temporarily default load intensity.
    let mut coordinates = String::new();
    command(&mut coordinates, geometry, p)?;
    let feature = match geometry {
        "_surface" => "_surfload",
        "_line" => "_lineload",
        "_point" => "_pointload",
        _ => unreachable!(),
    };
    text.push_str(feature);
    let numbers = coordinates.split_whitespace().skip(1).collect::<Vec<_>>();
    for xyz in numbers.chunks_exact(3) {
        write!(text, " ({} {} {})", xyz[0], xyz[1], xyz[2]).unwrap();
    }
    match geometry {
        "_surface" => load_properties(text, ["sigx", "sigy", "sigz"], force, true),
        "_line" => line_properties(text, force),
        "_point" => {
            load_properties(text, ["Fx", "Fy", "Fz"], force, true);
            load_properties(text, ["Mx", "My", "Mz"], moment, false);
        }
        _ => unreachable!(),
    }
    text.push('\n');
    Ok(())
}
fn material_commands(
    text: &mut String,
    entry: &stiffness::Entry,
    id: u64,
    gamma: f64,
) -> Result<(), String> {
    entry.material.validate()?;
    let m = entry.material;
    writeln!(
        text,
        "## FEM stiffness: {}",
        entry.name.replace(['\n', '\r'], " ")
    )
    .unwrap();
    if matches!(
        entry.family,
        stiffness::Family::Slab | stiffness::Family::Wall
    ) {
        writeln!(text, "_platemat \"Identification\" \"RCF_{id}\" \"MaterialType\" \"Elastic\" \"Gamma\" {gamma:.9} \"E1\" {:.9} \"StructNu12\" {:.9} \"d\" {:.9}", m.e_mpa * 1000., m.nu, m.thickness_mm / 1000.).unwrap();
    } else {
        if !entry.width_mm.is_finite() || entry.width_mm <= 0. {
            return Err(format!("Стержень {id}: некорректная ширина"));
        }
        writeln!(text, "_beammat \"Identification\" \"RCF_{id}\" \"MaterialType\" \"Elastic\" \"Gamma\" {gamma:.9} \"PredefinedCrossSectionType\" \"Solid rectangular beam\" \"Height\" {:.9} \"Width\" {:.9} \"E\" {:.9}", m.thickness_mm / 1000., entry.width_mm / 1000., m.e_mpa * 1000.).unwrap();
        writeln!(text, "## CHECK beam shear/torsion properties in PLAXIS; source nu={:.9} (beam nu command not verified).", m.nu).unwrap();
    }
    Ok(())
}

fn beam_axes(text: &mut String, ends: [[f64; 3]; 2], roll: f64) -> Result<(), String> {
    let basis =
        beam_diagrams::frame(ends, roll).ok_or("Невозможно определить местные оси стержня")?;
    // PLAXIS Height is along axis 2: its rectangular I2 = Height*Width^3/12.
    // FEM Height is along local Z; use that vector, not FEM local Y. The
    // right-handed PLAXIS axis 3 then points opposite to FEM local Y.
    let height = basis[2];
    writeln!(text, "_setproperties Lines[-1] \"AxisFunction\" \"Manual\" \"AxisVectorX\" {:.12} \"AxisVectorY\" {:.12} \"AxisVectorZ\" {:.12}", height[0], height[1], height[2]).unwrap();
    Ok(())
}
/// PLAXIS materials combine elastic properties and cross-section dimensions.
/// Define them before geometry so negative indices remain stable even when
/// importing into a nonempty document with preexisting materials.
#[derive(Default)]
struct MaterialCatalog {
    definitions: String,
    indices: BTreeMap<u64, i64>,
}
impl MaterialCatalog {
    fn build(
        all: &[Contour],
        materials: Option<&BTreeMap<u64, stiffness::Entry>>,
        loads: Option<&LoadExport>,
    ) -> Result<Self, String> {
        let mut out = Self::default();
        let Some(materials) = materials else {
            return Ok(out);
        };
        let mut unique = BTreeMap::new();
        for c in all.iter().filter(|c| {
            matches!(
                c.kind,
                Kind::Slab | Kind::Support | Kind::Beam | Kind::Column
            )
        }) {
            let entry = materials
                .get(&c.id)
                .ok_or_else(|| format!("Объект {}: нет назначенной жёсткости", c.id))?;
            let density = entry.material.weight.in_units(
                loads::ForceUnits::KiloNewton,
                loads.map_or(10., |l| l.gravity),
            );
            let gamma = loads.map_or(0., |l| density * l.weight_factor);
            if !density.is_finite() || !gamma.is_finite() || gamma < 0. {
                return Err(
                    "Plaxis: отрицательный/нечисловой коэффициент собственного веса не поддержан"
                        .into(),
                );
            }
            let mut canonical = String::new();
            material_commands(&mut canonical, entry, 0, gamma)?;
            // Names, source IDs, reinforcement and Slab/Wall or Beam/Column
            // distinctions do not change an exported PLAXIS section. Keep
            // source density/nu distinct even if this view has zero self-weight.
            let key = format!(
                "{}|rho={density:.9}|nu={:.9}",
                canonical.lines().find(|l| l.starts_with('_')).unwrap(),
                entry.material.nu
            );
            let next = unique.len() as i64;
            let index = if let Some(&index) = unique.get(&key) {
                index
            } else {
                material_commands(&mut out.definitions, entry, c.id, gamma)?;
                unique.insert(key, next);
                next
            };
            out.indices.insert(c.id, index);
        }
        let count = unique.len() as i64;
        for index in out.indices.values_mut() {
            *index -= count;
        }
        Ok(out)
    }
}
fn assign_latest(text: &mut String, surface: bool, material_index: i64) {
    let (feature, objects) = if surface {
        ("plate", "Surfaces")
    } else {
        ("beam", "Lines")
    };
    writeln!(
        text,
        "_{feature} {objects}[-1]\n_set {objects}[-1].{}.Material Materials[{material_index}]",
        if surface { "Plate" } else { "Beam" }
    )
    .unwrap();
}
#[derive(Default)]
struct LoadExport {
    factors: BTreeMap<u64, f64>,
    gravity: f64,
    weight_factor: f64,
    title: String,
    cut_actions: BTreeMap<[i64; 3], PointAction>,
}

#[derive(Clone, Copy)]
struct PointAction {
    xyz: [f64; 3],
    force: [f64; 3],
    moment: [f64; 3],
}

fn nonzero(values: [f64; 3]) -> bool {
    values.iter().any(|v| v.abs() >= 0.5e-9)
}

fn add_point_action(
    points: &mut BTreeMap<[i64; 3], PointAction>,
    xyz: [f64; 3],
    force: [f64; 3],
    moment: [f64; 3],
) -> Result<(), String> {
    if xyz.iter().any(|v| !v.is_finite() || v.abs() > 1e12) {
        return Err("Некорректные координаты точечной нагрузки PLAXIS".into());
    }
    let key = xyz.map(|v| (v * 1000.).round() as i64);
    let point = points.entry(key).or_insert(PointAction {
        xyz,
        force: [0.; 3],
        moment: [0.; 3],
    });
    for i in 0..3 {
        point.force[i] += force[i];
        point.moment[i] += moment[i];
    }
    // If coincident coordinates differ at rounding precision, preserve the
    // moment of the applied force about the chosen export point.
    let [dx, dy, dz] = std::array::from_fn(|i| (xyz[i] - point.xyz[i]) / 1000.);
    let [fx, fy, fz] = force;
    point.moment[0] += dy * fz - dz * fy;
    point.moment[1] += dz * fx - dx * fz;
    point.moment[2] += dx * fy - dy * fx;
    if point
        .force
        .iter()
        .chain(&point.moment)
        .any(|v| !v.is_finite())
    {
        return Err("Нечисловая сумма точечных нагрузок PLAXIS".into());
    }
    Ok(())
}
fn load_intensity(
    id: u64,
    load: &loads::LoadData,
    gravity: f64,
    factor: f64,
) -> Result<f64, String> {
    let q = load
        .magnitude
        .in_units(loads::ForceUnits::KiloNewton, gravity)
        * factor;
    if q.is_finite() {
        Ok(q)
    } else {
        Err(format!("Нагрузка {id}: некорректная интенсивность"))
    }
}

fn snap_load_boundaries(area: MultiPolygon<f64>) -> MultiPolygon<f64> {
    const STEP: f64 = crate::plan_trace::building_mesh::WELD_TOLERANCE_MM;
    area.map_coords(|p| ((p.x / STEP).round() * STEP, (p.y / STEP).round() * STEP).into())
        .remove_repeated_points()
}

fn add_pressure(
    zones: &mut Vec<(MultiPolygon<f64>, [f64; 3])>,
    area: MultiPolygon<f64>,
    q: [f64; 3],
) -> Result<(), String> {
    let Some(bounds) = area.bounding_rect() else {
        return Ok(());
    };
    let mut remainder = area.clone();
    let mut split = Vec::new();
    for (zone, pressure) in zones.iter_mut() {
        if !zone.bounding_rect().is_some_and(|r| r.intersects(&bounds)) {
            continue;
        }
        let overlap = snap_load_boundaries(zone.intersection(&area));
        if overlap.unsigned_area() <= 1e-6 {
            continue;
        }
        *zone = snap_load_boundaries(zone.difference(&area));
        remainder = snap_load_boundaries(remainder.difference(&overlap));
        let combined = std::array::from_fn(|i| pressure[i] + q[i]);
        if combined.iter().any(|v| !v.is_finite()) {
            return Err("Нечисловая сумма площадных нагрузок PLAXIS".into());
        }
        split.push((overlap, combined));
    }
    zones.retain(|(zone, _)| zone.unsigned_area() > 1e-6);
    zones.extend(split);
    if remainder.unsigned_area() > 1e-6 {
        zones.push((remainder, q));
    }
    Ok(())
}

struct PressurePlane {
    z_mm: f64,
    zones: Vec<(MultiPolygon<f64>, [f64; 3])>,
}

fn surface_load_zones(
    all: &[Contour],
    heights: &BTreeMap<u64, Vec<f64>>,
    loads: &LoadExport,
) -> Result<BTreeMap<i64, PressurePlane>, String> {
    let mut areas = all
        .iter()
        .filter(|c| {
            c.kind == Kind::LoadArea
                && c.load
                    .as_ref()
                    .is_some_and(|l| loads.factors.get(&l.case_id).is_some_and(|f| *f != 0.))
        })
        .collect::<Vec<_>>();
    // FEM uses the largest overlapping area intensity within each load case.
    // Partition in source intensity order, then apply the view coefficient.
    areas.sort_by(|a, b| {
        b.load
            .as_ref()
            .unwrap()
            .magnitude
            .in_units(loads::ForceUnits::KiloNewton, loads.gravity)
            .total_cmp(
                &a.load
                    .as_ref()
                    .unwrap()
                    .magnitude
                    .in_units(loads::ForceUnits::KiloNewton, loads.gravity),
            )
    });
    let mut covered = BTreeMap::<(u64, i64, usize), MultiPolygon<f64>>::new();
    let mut planes = BTreeMap::<i64, PressurePlane>::new();
    for c in areas {
        let l = c.load.as_ref().unwrap();
        let z = heights[&c.id][0];
        let level = (z * 100.).round() as i64;
        let plane = all
            .iter()
            .filter(|p| {
                if p.kind == Kind::Slab {
                    return (heights[&p.id][0] - z).abs() < 0.05;
                }
                if p.kind == Kind::Hole {
                    return p
                        .parent
                        .and_then(|id| heights.get(&id))
                        .is_some_and(|h| (h[0] - z).abs() < 0.05);
                }
                p.id == c.id || (p.kind == Kind::LoadHole && p.parent == Some(c.id))
            })
            .cloned()
            .collect::<Vec<_>>();
        let area = snap_load_boundaries(model::visible_load_area(&plane, c));
        let selected = if l.additive {
            area
        } else {
            let prior = covered
                .entry((l.case_id, level, l.direction.index()))
                .or_insert_with(|| MultiPolygon(vec![]));
            let selected = snap_load_boundaries(area.difference(prior));
            *prior = snap_load_boundaries(prior.union(&area));
            selected
        };
        let q = load_intensity(c.id, l, loads.gravity, loads.factors[&l.case_id])?;
        if q != 0. && selected.unsigned_area() > 1e-6 {
            let plane = planes.entry(level).or_insert_with(|| PressurePlane {
                z_mm: z,
                zones: vec![],
            });
            add_pressure(&mut plane.zones, selected, l.direction.force(q))?;
        }
    }
    Ok(planes)
}

fn export_loads(
    text: &mut String,
    all: &[Contour],
    heights: &BTreeMap<u64, Vec<f64>>,
    loads: &LoadExport,
    encoding: SurfaceEncoding,
    line_loads: &LineLoads,
) -> Result<usize, String> {
    writeln!(
        text,
        "## Loads: {}. Positive FEM down -> negative PLAXIS global Z.",
        loads.title.replace(['\n', '\r'], " ")
    )
    .unwrap();
    if all.iter().any(|c| {
        c.load.as_ref().is_some_and(|l| {
            (l.moment && c.kind != Kind::LoadPoint
                || l.direction == loads::Direction::NormalXoy
                    && (c.kind != Kind::LoadLine || l.moment))
                && loads.factors.get(&l.case_id).is_some_and(|f| *f != 0.)
        })
    }) {
        return Err(
            "Экспорт PLAXIS: моменты должны быть сосредоточенными, n(XOY) — линейной силой".into(),
        );
    }
    let mut count = 0;
    for plane in surface_load_zones(all, heights, loads)?.into_values() {
        for (zone, q) in plane.zones.into_iter().filter(|(_, q)| nonzero(*q)) {
            for part in surface_parts(zone, 0, encoding)? {
                surface_command(text, &part, plane.z_mm, Some(q))?;
                count += 1;
            }
        }
    }
    let mut points = BTreeMap::<[i64; 3], PointAction>::new();
    for c in all.iter().filter(|c| c.kind == Kind::LoadPoint) {
        let Some(l) = &c.load else {
            continue;
        };
        let Some(&factor) = loads.factors.get(&l.case_id).filter(|f| **f != 0.) else {
            continue;
        };
        model::validate_candidate(all, c).map_err(|e| format!("Нагрузка {}: {e}", c.id))?;
        let q = load_intensity(c.id, l, loads.gravity, factor)?;
        let z = heights[&c.id][0];
        let [x, y] = c.points[0];
        let (force, moment) = if l.moment {
            let mut moment = [0.; 3];
            moment[l.direction.index()] = q;
            ([0.; 3], moment)
        } else {
            (l.direction.force(q), [0.; 3])
        };
        add_point_action(&mut points, [x, y, z], force, moment)?;
    }
    for p in loads.cut_actions.values() {
        add_point_action(&mut points, p.xyz, p.force, p.moment)?;
    }
    for p in points
        .into_values()
        .filter(|p| nonzero(p.force) || nonzero(p.moment))
    {
        load_command(text, "_point", &[p.xyz], p.force, p.moment)?;
        count += 1;
    }
    Ok(count + line_loads.append_free(text)?)
}
fn encode(
    all: &[Contour],
    heights: &BTreeMap<u64, Vec<f64>>,
    materials: Option<&BTreeMap<u64, stiffness::Entry>>,
    loads: Option<&LoadExport>,
) -> Result<Export, String> {
    encode_with_rigid(all, heights, materials, loads, &RigidExport::default())
}
fn encode_with_rigid(
    all: &[Contour],
    heights: &BTreeMap<u64, Vec<f64>>,
    materials: Option<&BTreeMap<u64, stiffness::Entry>>,
    loads: Option<&LoadExport>,
    rigid: &RigidExport,
) -> Result<Export, String> {
    encode_with_surfaces(
        all,
        heights,
        materials,
        loads,
        rigid,
        SurfaceEncoding::Commands,
    )
}

fn encode_with_surfaces(
    all: &[Contour],
    heights: &BTreeMap<u64, Vec<f64>>,
    materials: Option<&BTreeMap<u64, stiffness::Entry>>,
    loads: Option<&LoadExport>,
    rigid: &RigidExport,
    encoding: SurfaceEncoding,
) -> Result<Export, String> {
    let mut text = String::from(
        "## Rconcrete FEM -> PLAXIS 3D Input
## Coordinates in METRES, force in kN. Use a COPY with UnitLength=m and UnitForce=kN.
## Slabs with openings may consist of several adjoining surfaces.
## Elastic properties when supplied; weight uses selected self-weight case coefficient.
## Beam axis 2 follows the rotated section height; check shear/torsion properties before calculation.
## No mesh, new, delete or save commands.
_gotostructures
",
    );
    let mut surfaces = 0;
    let mut lines = 0;
    let mut load_count = 0;
    let mut line_loads = LineLoads::collect(all, heights, loads)?;
    let mut catalog = MaterialCatalog::build(all, materials, loads)?;
    rigid.extend_catalog(&mut catalog)?;
    text.push_str(&catalog.definitions);
    for c in all.iter().filter(|c| {
        matches!(
            c.kind,
            Kind::Slab | Kind::Support | Kind::Beam | Kind::Column
        )
    }) {
        model::validate_candidate(all, c).map_err(|e| format!("Объект {}: {e}", c.id))?;
        let z = heights
            .get(&c.id)
            .ok_or_else(|| format!("Объект {}: не заданы отметки", c.id))?;
        let low = *z.first().ok_or("Отсутствует отметка объекта")?;
        writeln!(text, "## FEM {:?} ID {}", c.kind, c.id).unwrap();
        if materials.is_some() {
            if matches!(c.kind, Kind::Beam | Kind::Column) {
                writeln!(
                    text,
                    "## Source section rotation: {:.9} radians; applied through manual line axes.",
                    c.column_angle
                )
                .unwrap();
            }
        }
        match c.kind {
            Kind::Slab => {
                for part in surface_parts(slab_area(c, all)?, c.id, encoding)? {
                    surface_command(&mut text, &part, low, None)?;
                    if materials.is_some() {
                        assign_latest(&mut text, true, catalog.indices[&c.id]);
                    }
                    surfaces += 1;
                }
            }
            Kind::Beam => {
                let mut path = c.beam_path([low, low]);
                if !c.is_free_beam() {
                    path.iter_mut().for_each(|p| p[2] = low);
                }
                if c.closed() && !path.is_empty() {
                    path.push(path[0]);
                }
                for e in path.windows(2).filter(|e| e[0] != e[1]) {
                    let (segments, attached) = line_loads.append_beam(
                        &mut text,
                        [e[0], e[1]],
                        catalog.indices.get(&c.id).copied(),
                        c.column_angle,
                    )?;
                    lines += segments;
                    load_count += attached;
                }
            }
            Kind::Support => {
                let mut path = c.points.clone();
                if c.closed() && !path.is_empty() {
                    path.push(path[0]);
                }
                for edge in path.windows(2) {
                    if edge[0] == edge[1] {
                        continue;
                    }
                    let [a, b] = [edge[0], edge[1]];
                    let top = *z.last().unwrap();
                    if top - low <= 0. {
                        return Err(format!("Стена {}: некорректная высота", c.id));
                    }
                    command(
                        &mut text,
                        "_surface",
                        &[
                            [a[0], a[1], low],
                            [b[0], b[1], low],
                            [b[0], b[1], top],
                            [a[0], a[1], top],
                        ],
                    )?;
                    if materials.is_some() {
                        assign_latest(&mut text, true, catalog.indices[&c.id]);
                    }
                    surfaces += 1;
                }
            }
            Kind::Column => {
                let p = c.points[0];
                let top = *z.last().unwrap();
                if top - low <= 0. {
                    return Err(format!("Колонна {}: некорректная высота", c.id));
                }
                let ends = [[p[0], p[1], low], [p[0], p[1], top]];
                command(&mut text, "_line", &ends)?;
                beam_axes(&mut text, ends, c.column_angle)?;
                if materials.is_some() {
                    assign_latest(&mut text, false, catalog.indices[&c.id]);
                }
                lines += 1;
            }
            _ => {}
        }
    }
    if surfaces + lines == 0 {
        return Err("Нет геометрии для экспорта в Plaxis".into());
    }
    let (segments, attached) = rigid.append(&mut text, &mut line_loads)?;
    lines += segments;
    load_count += attached;
    if let Some(loads) = loads {
        load_count += export_loads(&mut text, all, heights, loads, encoding, &line_loads)?;
        writeln!(text, "## Exported load features: {load_count}").unwrap();
    }
    Ok(Export {
        text,
        surfaces,
        lines,
        loads: load_count,
    })
}
impl App {
    pub(super) fn plaxis_export_options(&mut self, ui: &mut egui::Ui) {
        self.plaxis_cut_controls(ui);
    }

    pub(super) fn paint_plaxis_cut(
        &self,
        painter: &egui::Painter,
        project: impl Fn([f64; 3]) -> (egui::Pos2, f64),
        center: [f64; 3],
        extent: f64,
    ) {
        let Ok(Some(z)) = self.plaxis_cut_level() else {
            return;
        };
        let reach = extent * 0.5;
        let corners = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]]
            .map(|[x, y]| project([center[0] + x * reach, center[1] + y * reach, z]).0);
        let color = egui::Color32::from_rgb(87, 202, 238);
        painter.add(egui::Shape::closed_line(
            corners.to_vec(),
            egui::Stroke::new(1.5_f32, color),
        ));
        if let Some(corner) = corners
            .iter()
            .filter(|&&pos| painter.clip_rect().contains(pos))
            .min_by(|a, b| a.y.total_cmp(&b.y))
        {
            painter.text(
                *corner + egui::vec2(5., -4.),
                egui::Align2::LEFT_BOTTOM,
                format!("Подрезка PLAXIS · {:.3} м", z / 1000.),
                egui::FontId::proportional(13.),
                color,
            );
        }
    }

    fn encode_plaxis_view(&self, target: ExportTarget) -> Result<Export, String> {
        self.encode_plaxis_sources(target, false)
    }

    pub(super) fn has_plaxis_structure_selection(&self) -> bool {
        self.contours.iter().any(|c| {
            matches!(
                c.kind,
                Kind::Slab | Kind::Support | Kind::Beam | Kind::Column
            ) && self.is_selected(c.id)
        })
    }

    fn encode_plaxis_sources(
        &self,
        target: ExportTarget,
        selected: bool,
    ) -> Result<Export, String> {
        let mut heights = self
            .contours
            .iter()
            .map(|c| (c.id, self.source_heights(c)))
            .collect();
        let library = self.stiffnesses.for_variant(self.stiffness_variant);
        let materials: BTreeMap<_, _> = self
            .contours
            .iter()
            .filter(|c| {
                matches!(
                    c.kind,
                    Kind::Slab | Kind::Support | Kind::Beam | Kind::Column
                )
            })
            .filter_map(|c| library.resolved_entry(c.id).map(|entry| (c.id, entry)))
            .collect();
        let weights = self.view_weights()?;
        let factors = weights.iter().copied().collect::<BTreeMap<_, _>>();
        let weight_factor = self
            .load_cases
            .iter()
            .filter(|c| c.kind == loads::LoadType::SelfWeight)
            .map(|c| factors.get(&c.id).copied().unwrap_or(0.))
            .sum();
        let title = if self.result_by_combinations {
            self.combinations
                .iter()
                .find(|c| c.id == self.active_combination)
                .map(|c| c.name.clone())
                .unwrap_or_default()
        } else {
            self.load_cases
                .iter()
                .find(|c| c.id == self.active_load)
                .map(|c| c.name.clone())
                .unwrap_or_default()
        };
        let cut_level = if selected {
            None
        } else {
            self.plaxis_cut_level()?
        };
        let cut_actions = cut_level
            .map(|z| self.plaxis_cut_actions(z, &weights))
            .transpose()?
            .unwrap_or_default();
        let loads = LoadExport {
            factors,
            gravity: self.gravity,
            weight_factor,
            title: format!(
                "{} / {}",
                title,
                self.displayed_combination_variant().label()
            ),
            cut_actions,
        };
        let scope;
        let sources = if selected {
            if !self.has_plaxis_structure_selection() {
                return Err("Выделите плиты, стены, балки или колонны для экспорта".into());
            }
            scope = self
                .contours
                .iter()
                .filter(|c| match c.kind {
                    Kind::Hole | Kind::LoadHole | Kind::WallOpening => {
                        c.parent.is_some_and(|id| self.is_selected(id))
                    }
                    _ => self.is_selected(c.id),
                })
                .cloned()
                .collect::<Vec<_>>();
            scope.as_slice()
        } else {
            &self.contours
        };
        let mut rigid = RigidExport::build(
            sources,
            &heights,
            &materials,
            self.support_height.rigid_columns,
            self.mesh_size,
        )?;
        let retained;
        let contours = if let Some(z) = cut_level {
            retained = cut::geometry(sources, &mut heights, z)?;
            rigid.segments.retain(|segment| {
                segment
                    .iter()
                    .all(|p| p[2] <= z + crate::plan_trace::building_mesh::WELD_TOLERANCE_MM)
            });
            if rigid.segments.is_empty() {
                rigid.material = None;
            }
            retained.as_slice()
        } else {
            sources
        };
        if matches!(target, ExportTarget::Python) {
            python::encode_with_rigid(contours, &heights, Some(&materials), Some(&loads), &rigid)
        } else {
            let encoding = if matches!(target, ExportTarget::Project) {
                SurfaceEncoding::Project
            } else {
                SurfaceEncoding::Commands
            };
            encode_with_surfaces(
                contours,
                &heights,
                Some(&materials),
                Some(&loads),
                &rigid,
                encoding,
            )
        }
    }
    pub(super) fn export_plaxis_project(&mut self, selected: bool) {
        use plaxis_offline_writer::project;
        use std::io::{Cursor, Write};

        let result = (|| -> Result<Option<String>, String> {
            let Some(path) = rfd::FileDialog::new()
                .add_filter("Проект PLAXIS 3D в ZIP", &["zip"])
                .set_file_name("Rconcrete_Plaxis3D.zip")
                .save_file()
            else {
                return Ok(None);
            };
            let project_name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty() && *s != "." && *s != "..")
                .ok_or("Нужно имя проекта PLAXIS")?
                .replace('.', "_");
            let source = self.encode_plaxis_sources(ExportTarget::Project, selected)?;
            let native = project::encode(&source.text, &project_name)?;
            let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            archive
                .start_file(format!("{project_name}.p3d"), options)
                .map_err(|e| e.to_string())?;
            archive
                .write_all(project::project_history())
                .map_err(|e| e.to_string())?;
            archive
                .start_file(format!("{project_name}.p3dat/data.plxml"), options)
                .map_err(|e| e.to_string())?;
            archive.write_all(&native.xml).map_err(|e| e.to_string())?;
            let bytes = archive.finish().map_err(|e| e.to_string())?.into_inner();
            crate::plan_trace::platform::write(&path, &bytes).map_err(|e| e.to_string())?;
            Ok(Some(format!(
                "Проект PLAXIS сохранён. Пластины {}, стержни {}, нагрузки {}.",
                native.plates,
                native.beams,
                native.area_loads + native.line_loads + native.point_loads,
            )))
        })();
        match result {
            Ok(Some(message)) => self.status = message,
            Ok(None) => {}
            Err(error) => self.status = format!("Экспорт проекта PLAXIS: {error}"),
        }
    }

    pub(super) fn export_plaxis_python(&mut self) {
        let result = (|| -> Result<Option<String>, String> {
            let export = self.encode_plaxis_view(ExportTarget::Python)?;
            let Some(path) = rfd::FileDialog::new()
                .add_filter("Plaxis Python", &["py"])
                .set_file_name("Rconcrete_Plaxis3D.py")
                .save_file()
            else {
                return Ok(None);
            };
            crate::plan_trace::platform::write(&path, export.text.as_bytes())
                .map_err(|e| format!("Не удалось сохранить Python-скрипт: {e}"))?;
            crate::plan_trace::platform::write(&path.with_extension("cmd"), python::launcher())
                .map_err(|e| format!("Не удалось сохранить CMD запуска: {e}"))?;
            Ok(Some(format!(
                "Python-скрипт Plaxis и CMD запуска сохранены: {}. {} линий, {} нагрузок. Запустите Remote Scripting в обычном Plaxis Input; единицы м, кН. Обновление интерфейса не отключается.",
                path.display(),
                export.lines,
                export.loads,
            )))
        })();
        match result {
            Ok(Some(message)) => self.status = message,
            Ok(None) => {}
            Err(e) => self.status = format!("Экспорт Plaxis: {e}"),
        }
    }
}

#[cfg(test)]
#[path = "plaxis_cut_tests.rs"]
mod cut_tests;
#[cfg(test)]
#[path = "plaxis_material_tests.rs"]
mod material_tests;
#[cfg(test)]
#[path = "plaxis_rigid_tests.rs"]
mod rigid_tests;
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_area_loads_sum_in_disjoint_zones_with_the_plate_opening() {
        let rect = |id, kind: &str, parent, [x0, y0, x1, y1]: [f64; 4]| -> Contour {
            serde_json::from_value(serde_json::json!({
                "id":id,"kind":kind,"parent":parent,"points":[[x0,y0],[x1,y0],[x1,y1],[x0,y1]],
                "support_open":false,"load":null,"refinement":null,"curves":[]
            }))
            .unwrap()
        };
        let load = |id, case_id, q, additive, bounds| {
            let mut c = rect(id, "LoadArea", None::<u64>, bounds);
            c.load = Some(loads::LoadData {
                direction: Default::default(),
                moment: false,
                additive,
                name: String::new(),
                mesh_constraint: false,
                case_id,
                closed: true,
                magnitude: loads::Magnitude {
                    value: q,
                    units: loads::ForceUnits::KiloNewton,
                },
            });
            c
        };
        let outer = [0., 0., 4000., 4000.];
        let inner = [1000., 1000., 3000., 3000.];
        let hole = rect(2, "Hole", Some(1), [1500., 1500., 2500., 2500.]);
        let all = vec![
            rect(1, "Slab", None::<u64>, outer),
            hole,
            load(3, 1, 10., false, outer),
            load(4, 2, 40., false, inner),
            load(5, 1, 5., false, inner),
            load(6, 1, 5., true, [1000., 1000., 2000., 3000.]),
        ];
        let heights = all.iter().map(|c| (c.id, vec![8900.])).collect();
        let loads = LoadExport {
            factors: [(1, 1.), (2, 0.5)].into(),
            gravity: 10.,
            weight_factor: 0.,
            title: String::new(),
            ..Default::default()
        };
        let actual = surface_load_zones(&all, &heights, &loads).unwrap();
        let plane = &actual[&890000];
        assert_eq!(plane.z_mm, 8900.);
        assert_eq!(plane.zones.len(), 3);
        for (i, (zone, q)) in plane.zones.iter().enumerate() {
            assert!(
                (zone.unsigned_area() / 1e6 - if q[2] == -10. { 12. } else { 1.5 }).abs() < 1e-8
            );
            assert!(matches!(*q, [0., 0., -10. | -30. | -35.]));
            assert!(zone.intersection(&polygon(&all[1].points)).unsigned_area() <= 1e-6);
            assert!(plane.zones[..i]
                .iter()
                .all(|(other, _)| zone.intersection(other).unsigned_area() <= 1e-6));
        }
        let resultant = plane
            .zones
            .iter()
            .map(|(zone, q)| q[2] * zone.unsigned_area() / 1e6)
            .sum::<f64>();
        assert!((resultant + 217.5).abs() < 1e-8);
    }

    #[test]
    fn slab_opening_remains_empty_and_commands_are_append_only_metres() {
        let c = |id, kind: &str, parent, points: Vec<Point>| -> Contour {
            serde_json::from_value(
                serde_json::json!({"id":id,"kind":kind,"parent":parent,"points":points,
                "support_open":false,"load":null,"refinement":null,"curves":[]}),
            )
            .unwrap()
        };
        let slab = c(
            1,
            "Slab",
            None::<u64>,
            vec![[0., 0.], [4000., 0.], [4000., 4000.], [0., 4000.]],
        );
        let hole = c(
            2,
            "Hole",
            Some(1),
            vec![
                [1000., 1000.],
                [3000., 1000.],
                [3000., 3000.],
                [1000., 3000.],
            ],
        );
        let all = vec![slab, hole];
        let area = slab_area(&all[0], &all).unwrap();
        let parts = surface_parts(area, 1, SurfaceEncoding::Commands).unwrap();
        assert!((parts.iter().map(Area::unsigned_area).sum::<f64>() - 12e6).abs() < 1e-5);
        for part in &parts {
            assert!(part.intersection(&polygon(&all[1].points)).unsigned_area() < 1e-5);
        }
        let export = encode(&all, &BTreeMap::from([(1, vec![3500.])]), None, None).unwrap();
        assert!(export
            .text
            .lines()
            .filter(|l| !l.starts_with("##"))
            .all(|l| l == "_gotostructures" || l.starts_with("_surface ")));
        assert!(export.text.contains("3.500000000"));
        assert!(!export.text.contains("3500.000000000"));
    }
    #[test]
    fn plaxis_loads_preserve_downward_sign_units_case_factor_and_opening() {
        let make = |id, kind: &str, p: Vec<Point>| -> Contour {
            serde_json::from_value(serde_json::json!({"id":id,"kind":kind,"points":p,"parent":null,"support_open":false,"load":null,"refinement":null,"curves":[]})).unwrap()
        };
        let slab = make(
            1,
            "Slab",
            vec![[0., 0.], [4000., 0.], [4000., 4000.], [0., 4000.]],
        );
        let mut area = slab.clone();
        area.id = 2;
        area.kind = Kind::LoadArea;
        area.load = Some(loads::LoadData {
            direction: Default::default(),
            moment: false,
            additive: false,
            name: "q".into(),
            mesh_constraint: false,
            case_id: 1,
            magnitude: loads::Magnitude {
                value: 1.5,
                units: loads::ForceUnits::TonForce,
            },
            closed: true,
        });
        let mut hole = make(
            3,
            "Hole",
            vec![
                [1000., 1000.],
                [3000., 1000.],
                [3000., 3000.],
                [1000., 3000.],
            ],
        );
        hole.parent = Some(1);
        let mut point = make(4, "LoadPoint", vec![[500., 500.]]);
        point.load = area.load.clone();
        point.load.as_mut().unwrap().magnitude.value = 2.;
        let mut line = make(5, "LoadLine", vec![[0., 0.], [4000., 0.]]);
        line.support_open = true;
        line.load = point.load.clone();
        line.load.as_mut().unwrap().closed = false;
        let all = vec![slab, area, hole, point, line];
        let heights = all.iter().map(|c| (c.id, vec![3000.])).collect();
        let loads = LoadExport {
            factors: BTreeMap::from([(1, 2.)]),
            gravity: 10.,
            weight_factor: 0.,
            title: "test".into(),
            ..Default::default()
        };
        let mut text = String::new();
        let line_loads = LineLoads::collect(&all, &heights, Some(&loads)).unwrap();
        assert!(
            export_loads(
                &mut text,
                &all,
                &heights,
                &loads,
                SurfaceEncoding::Commands,
                &line_loads
            )
            .unwrap()
                >= 3
        );
        assert!(text.contains("\"sigz\" -30.000000000"));
        assert!(text.contains("\"Fz\" -40.000000000"));
        assert!(text.contains("\"qz_start\" -40.000000000 \"qz_end\" -40.000000000"));
        assert!(text.contains("_pointload (0.500000000 0.500000000 3.000000000)"));
        assert!(!text.contains("_set "));
        let area_sum = text
            .lines()
            .filter(|s| s.starts_with("_surfload "))
            .map(|s| {
                let coordinates = s.split("\"sigz\"").next().unwrap().replace(['(', ')'], " ");
                let v = coordinates
                    .split_whitespace()
                    .skip(1)
                    .map(|s| s.parse::<f64>().unwrap())
                    .collect::<Vec<_>>();
                let p = v.chunks_exact(3).map(|p| [p[0], p[1]]).collect::<Vec<_>>();
                assert!(
                    polygon(&p)
                        .intersection(&polygon(
                            &all[2]
                                .points
                                .iter()
                                .map(|p| [p[0] / 1000., p[1] / 1000.])
                                .collect::<Vec<_>>()
                        ))
                        .unsigned_area()
                        < 1e-7
                );
                polygon(&p).unsigned_area()
            })
            .sum::<f64>();
        assert!((area_sum - 12.).abs() < 1e-7);

        let entry = stiffness::Library::legacy_fixture().entries[&1].clone();
        let materials = BTreeMap::from([(1, entry)]);
        let native = encode_with_surfaces(
            &all,
            &heights,
            Some(&materials),
            Some(&loads),
            &RigidExport::default(),
            SurfaceEncoding::Project,
        )
        .unwrap();
        let project = plaxis_offline_writer::project::encode(&native.text, "Openings").unwrap();
        assert_eq!((project.plates, project.area_loads), (1, 1));
        assert_eq!((project.line_loads, project.point_loads), (1, 1));
        let load_payload = native
            .text
            .lines()
            .find_map(|line| line.strip_prefix("_surfload_rings "))
            .unwrap();
        let (rings, intensity): (Vec<Vec<[f64; 3]>>, [f64; 3]) =
            serde_json::from_str(load_payload).unwrap();
        assert_eq!(rings.len(), 2);
        let projected =
            |ring: &[[f64; 3]]| polygon(&ring.iter().map(|[x, y, _]| [*x, *y]).collect::<Vec<_>>());
        assert!((projected(&rings[0]).unsigned_area() - 16.).abs() < 1e-7);
        assert!((projected(&rings[1]).unsigned_area() - 4.).abs() < 1e-7);
        assert_eq!(intensity, [0., 0., -30.]);

        let mut skipped = String::new();
        let other = LoadExport {
            factors: BTreeMap::from([(2, 1.)]),
            ..loads
        };
        assert_eq!(
            export_loads(
                &mut skipped,
                &all,
                &heights,
                &other,
                SurfaceEncoding::Commands,
                &LineLoads::collect(&all, &heights, Some(&other)).unwrap()
            )
            .unwrap(),
            0
        );
    }
}
