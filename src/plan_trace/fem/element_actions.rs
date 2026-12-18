//! Lazy physical end actions of one FE. No assembled-system reconstruction.
//! Forces act in global +X,+Y,+Z; couples use the right-hand rule (kN, kN m).
//! Direct nodal forces/couples are external actions of the node, not loads of
//! an arbitrarily chosen adjacent element. Distributed/interpolated FE loads
//! are subtracted from its internal vector.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PhysicalElement {
    Surface(usize),
    Beam(usize),
}

#[derive(Clone, Debug)]
pub struct NodalAction {
    pub node: usize,
    pub force_kn: [f64; 3],
    pub moment_knm: [f64; 3],
}

/// Shared geometric load stream. The assembly sink preserves the original
/// virtual-work owner of direct nodal loads for its cut trace. The element
/// inspection sink keeps those nodal loads separate from equivalent FE loads.
pub(super) enum LoadEvent {
    Point {
        surface: usize,
        world_m: Point,
        local: Point,
        force: V3,
        direct_node: bool,
    },
    Pressure {
        surface: usize,
        force: V3,
    },
    SelfWeight {
        surface: usize,
    },
    NodeForce {
        owner: usize,
        node: usize,
        force: V3,
    },
    NodeMoment {
        owner: usize,
        node: usize,
        axis: usize,
        value: f64,
        load_id: u64,
    },
}

/// The order of point ownership and overlapping area loads is identical for
/// solving and inspection. Restriction is applied only after ownership has
/// been resolved against the complete physical surface/index geometry.
pub(super) fn visit_loads(
    mesh: &Mesh,
    scene: &Scene,
    all: &[Contour],
    case: &LoadCase,
    index: &Index,
    owner: &BTreeMap<usize, usize>,
    point_nodes: &BTreeMap<u64, (usize, usize)>,
    g: f64,
    _step: f64,
    restrict: Option<usize>,
    mut contains: impl FnMut(usize, Point) -> Option<Point>,
    mut emit: impl FnMut(LoadEvent) -> Result<(), String>,
) -> Result<(), String> {
    let mut area_pressure = vec![[None; 3]; restrict.map_or(scene.surfaces.len(), |_| 1)];
    for load in all
        .iter()
        .filter(|c| c.load.as_ref().is_some_and(|l| l.case_id == case.id))
    {
        super::super::progress::check_cancel()?;
        let data = load.load.as_ref().unwrap();
        let q = data.magnitude.in_units(ForceUnits::KiloNewton, g);
        if data.direction == super::super::super::loads::Direction::NormalXoy
            && (load.kind != Kind::LoadLine || data.moment)
        {
            return Err(format!(
                "Нагрузка {}: n(XOY) доступно только для линейной силы",
                load.id
            ));
        }
        if !q.is_finite() {
            return Err("Нечисловая нагрузка".into());
        }
        if q == 0. && load.kind != Kind::LoadArea {
            continue;
        }
        let points = load
            .points
            .iter()
            .map(|p| p.map(|v| v / 1000.))
            .collect::<Vec<_>>();
        match load.kind {
            Kind::LoadPoint => {
                let exact = point_nodes.get(&load.id).copied();
                let nodal_z = Some(
                    mesh.building
                        .as_ref()
                        .map_or(0., |b| b.layout.source_z(load, all)),
                );
                if data.moment {
                    let (node, owner) = exact
                        .ok_or_else(|| format!("Момент {}: на его отметке нет узла КЭ", load.id))?;
                    emit(LoadEvent::NodeMoment {
                        owner,
                        node,
                        axis: data.direction.index(),
                        value: q,
                        load_id: load.id,
                    })?;
                } else {
                    let force = data.direction.force(q);
                    let vertical = data.direction == super::super::super::loads::Direction::Z;
                    let on_plate = vertical
                        && emit_point(
                            mesh,
                            scene,
                            index,
                            owner,
                            restrict,
                            points[0],
                            force,
                            load,
                            nodal_z,
                            &mut contains,
                            &mut emit,
                        )?;
                    if !on_plate {
                        if let Some((node, owner)) = exact {
                            emit(LoadEvent::NodeForce { owner, node, force })?;
                        } else if vertical
                            || !emit_point(
                                mesh,
                                scene,
                                index,
                                owner,
                                restrict,
                                points[0],
                                force,
                                load,
                                nodal_z,
                                &mut contains,
                                &mut emit,
                            )?
                        {
                            let [x, y] = load.points[0];
                            let z = mesh
                                .building
                                .as_ref()
                                .map_or(0., |b| b.layout.source_z(load, all));
                            return Err(format!("Нагрузка {} вне плиты и узлов стержней. X={x:.1}, Y={y:.1}, Z={z:.1} мм", load.id));
                        }
                    }
                }
            }
            Kind::LoadLine => {
                for [a, b] in points
                    .windows(2)
                    .map(|p| [p[0], p[1]])
                    .chain(load.closed().then(|| [*points.last().unwrap(), points[0]]))
                {
                    let candidates = index
                        .query(
                            super::super::line_quadrature::bounds(a, b),
                            mesh.elements.len(),
                        )
                        .into_iter()
                        .filter(|&display| mesh.load_matches_element(load, display))
                        .filter_map(|display| owner.get(&display).copied())
                        .collect::<BTreeSet<_>>();
                    let polygons = candidates.iter().map(|&surface| {
                        scene.surfaces[surface]
                            .nodes
                            .iter()
                            .map(|&n| [scene.xyz[n][0] / 1000., scene.xyz[n][1] / 1000.])
                            .collect::<Vec<_>>()
                    });
                    super::super::line_quadrature::integrate(a, b, polygons, |p, ds| {
                        let _ = emit_point(
                            mesh,
                            scene,
                            index,
                            owner,
                            restrict,
                            p,
                            data.direction.line_force(q * ds, a, b),
                            load,
                            None,
                            &mut contains,
                            &mut emit,
                        )?;
                        Ok(())
                    })?;
                }
            }
            Kind::LoadArea => {
                let area = effective_load_area(all, load);
                let candidates = index
                    .query(bbox(&points), mesh.elements.len())
                    .into_iter()
                    .filter(|&display| mesh.load_matches_element(load, display))
                    .filter_map(|display| owner.get(&display).copied())
                    .filter(|&surface| restrict.is_none_or(|selected| selected == surface))
                    .collect::<BTreeSet<_>>();
                for surface in candidates {
                    let polygon = polygon(
                        &scene.surfaces[surface]
                            .nodes
                            .iter()
                            .map(|&n| [scene.xyz[n][0] / 1000., scene.xyz[n][1] / 1000.])
                            .collect::<Vec<_>>(),
                    );
                    if area.0.iter().any(|a| polygon_area_load_hits(&polygon, a)) {
                        let delta = area_pressure_delta_for(
                            &mut area_pressure[if restrict.is_some() { 0 } else { surface }]
                                [data.direction.index()],
                            q,
                            data.additive,
                        );
                        emit(LoadEvent::Pressure {
                            surface,
                            force: data.direction.force(delta),
                        })?;
                    }
                }
            }
            _ => {}
        }
    }
    if case.kind == LoadType::SelfWeight {
        for surface in 0..scene.surfaces.len() {
            if restrict.is_none_or(|selected| selected == surface) {
                emit(LoadEvent::SelfWeight { surface })?;
            }
        }
    }
    Ok(())
}

fn emit_point(
    mesh: &Mesh,
    scene: &Scene,
    index: &Index,
    owner: &BTreeMap<usize, usize>,
    restrict: Option<usize>,
    point: Point,
    force: V3,
    load: &Contour,
    nodal_z: Option<f64>,
    contains: &mut impl FnMut(usize, Point) -> Option<Point>,
    emit: &mut impl FnMut(LoadEvent) -> Result<(), String>,
) -> Result<bool, String> {
    for display in index.query(
        [
            point[0] - 1e-9,
            point[1] - 1e-9,
            point[0] + 1e-9,
            point[1] + 1e-9,
        ],
        mesh.elements.len(),
    ) {
        if !mesh.load_matches_element(load, display) {
            continue;
        }
        let Some(&surface) = owner.get(&display) else {
            continue;
        };
        if let Some(local) = contains(surface, point) {
            if restrict.is_none_or(|selected| selected == surface) {
                emit(LoadEvent::Point {
                    surface,
                    world_m: point,
                    local,
                    force,
                    direct_node: nodal_z.is_some_and(|z| {
                        scene.surfaces[surface].nodes.iter().any(|&n| {
                            let q = scene.xyz[n];
                            (q[0] - point[0] * 1000.).abs() < 1e-5
                                && (q[1] - point[1] * 1000.).abs() < 1e-5
                                && (q[2] - z).abs() < 1e-5
                        })
                    }),
                })?;
            }
            return Ok(true);
        }
    }
    Ok(false)
}

/// Exact-node matching, including its historical first-surface cut-trace owner.
/// Keeping it shared avoids a second, subtly different ownership policy in UI.
pub(in crate::plan_trace::fem) fn point_load_nodes(
    mesh: &Mesh,
    scene: &Scene,
    all: &[Contour],
) -> (BTreeMap<u64, (usize, usize)>, BTreeMap<usize, [bool; 3]>) {
    let mut found = BTreeMap::new();
    let mut axes = BTreeMap::<usize, [bool; 3]>::new();
    if let Some(building) = mesh.building.as_ref().filter(|_| {
        all.iter()
            .any(|c| c.kind == Kind::LoadPoint && c.load.is_some())
    }) {
        let nodes = rstar::RTree::bulk_load(
            scene
                .xyz
                .iter()
                .copied()
                .enumerate()
                .map(|(id, point)| rstar::primitives::GeomWithData::new(point, id))
                .collect(),
        );
        for c in all
            .iter()
            .filter(|c| c.kind == Kind::LoadPoint && c.load.is_some())
        {
            let Some(&[x, y]) = c.points.first() else {
                continue;
            };
            let z = building.layout.source_z(c, all);
            if let Some(n) = nodes.nearest_neighbor(&[x, y, z]).filter(|n| {
                let p = n.geom();
                (p[0] - x).abs() < 1e-5 && (p[1] - y).abs() < 1e-5 && (p[2] - z).abs() < 1e-5
            }) {
                found.insert(c.id, n.data);
                let load = c.load.as_ref().unwrap();
                if load.moment && load.direction.index() < 3 {
                    axes.entry(n.data).or_default()[load.direction.index()] = true;
                }
            }
        }
    }
    let mut owner = BTreeMap::new();
    let loaded = found.values().copied().collect::<BTreeSet<_>>();
    for (i, surface) in scene.surfaces.iter().enumerate() {
        for &node in &surface.nodes {
            if loaded.contains(&node) {
                owner.entry(node).or_insert(i);
            }
        }
    }
    (
        found
            .into_iter()
            .map(|(id, n)| {
                (
                    id,
                    (n, owner.get(&n).copied().unwrap_or(scene.surfaces.len())),
                )
            })
            .collect(),
        axes,
    )
}

/// Indexing needs only display bounds, never Triangle stiffness/interpolation.
fn geometry_index(mesh: &Mesh, step_mm: f64) -> Index {
    let mut index = Index {
        step: step_mm / 1000.,
        bins: BTreeMap::new(),
        large: vec![],
    };
    for (i, e) in mesh.elements.iter().enumerate() {
        let bounds = bbox(&e.nodes.map(|n| mesh.nodes[n].xy.map(|v| v / 1000.)));
        let [a, b, x, y] = index.range(bounds);
        if (x - a + 1) as f64 * (y - b + 1) as f64 > 4096. {
            index.large.push(i);
            continue;
        }
        for u in a..=x {
            for v in b..=y {
                index.bins.entry((u, v)).or_default().push(i);
            }
        }
    }
    index
}

fn surface_shape(scene: &Scene, surface: usize, xy_m: Point) -> Option<Point> {
    let s = scene.surfaces.get(surface)?;
    let p = s
        .nodes
        .iter()
        .map(|&n| scene.xyz[n].map(|v| v / 1000.))
        .collect::<Vec<_>>();
    let first = unit(sub(p[1], p[0]));
    let normal = unit(cross(first, sub(*p.last()?, p[0])));
    let wall_axis = cross([0., 0., 1.], normal);
    let e1 = if s.support.is_some() && dot(wall_axis, wall_axis) > 1e-24 {
        unit(wall_axis)
    } else {
        first
    };
    let e2 = cross(normal, e1);
    let local_points = p
        .iter()
        .map(|&point| {
            let d = sub(point, p[0]);
            [dot(d, e1), dot(d, e2)]
        })
        .collect::<Vec<_>>();
    let d = sub([xy_m[0], xy_m[1], p[0][2]], p[0]);
    let local = [dot(d, e1), dot(d, e2)];
    if s.nodes.len() == 4 {
        super::super::mitc4::Quad4::new(local_points.try_into().ok()?)
            .ok()?
            .natural(local)?;
    } else {
        let triangle = Triangle::new(local_points.try_into().ok()?).ok()?;
        if !triangle
            .barycentric(local)
            .iter()
            .all(|v| (-1e-8..=1. + 1e-8).contains(v))
        {
            return None;
        }
    }
    Some(local)
}

fn source_case<'a>(cases: &'a [CaseResult], id: u64) -> Result<&'a CaseResult, String> {
    cases
        .iter()
        .find(|c| c.id == id)
        .ok_or_else(|| format!("Нет результатов загружения {id}"))
}

fn weighted_values<const N: usize>(
    cases: &[CaseResult],
    nonlinear: Option<&NonlinearResult>,
    weights: &[(u64, f64)],
    value: impl Fn(&CaseResult) -> Result<[f64; N], String>,
) -> Result<[f64; N], String> {
    let offset = nonlinear
        .map(|n| value(&n.offset))
        .transpose()?
        .unwrap_or([0.; N]);
    let mut result = offset;
    for &(id, w) in weights {
        if !w.is_finite() {
            return Err("Нечисловой коэффициент загружения".into());
        }
        if w == 0. {
            continue;
        }
        let v = value(source_case(cases, id)?)?;
        for a in 0..N {
            result[a] += w * (v[a] - offset[a]);
        }
    }
    Ok(result)
}

fn physical_cell(
    scene: &Scene,
    selected: usize,
    material: Material,
    kind: ElementType,
) -> Result<(Cell3, Vec<[Row; 3]>, usize), String> {
    let source = scene
        .surfaces
        .get(selected)
        .ok_or("Выбранный КЭ отсутствует")?;
    let mut surface = source.clone();
    surface.nodes = (0..source.nodes.len()).collect();
    surface.material = material;
    let local = Scene {
        xyz: source.nodes.iter().map(|&n| scene.xyz[n]).collect(),
        surfaces: vec![surface],
        ..Default::default()
    };
    // Empty rigid groups request full physical node rotations from the existing
    // frame policy. No rigid projection/constraint is applied to this local FE.
    let independent = (0..source.nodes.len())
        .map(|master| crate::plan_trace::columns::Rigid {
            master,
            nodes: vec![],
        })
        .collect::<Vec<_>>();
    let (mut cells, _, ndof, rotations) = build_with_rigid(
        &local,
        kind,
        super::super::beam::Theory::default(),
        &independent,
        &BTreeMap::new(),
    )?;
    Ok((cells.remove(0), rotations, ndof))
}

fn physical_displacement(
    nodes: &[usize],
    rotations: &[[Row; 3]],
    ndof: usize,
    cases: &[CaseResult],
    nonlinear: Option<&NonlinearResult>,
    weights: &[(u64, f64)],
) -> Result<Vec<f64>, String> {
    let mut q = vec![0.; ndof];
    for (i, &node) in nodes.iter().enumerate() {
        let six = weighted_values(cases, nonlinear, weights, |case| {
            if let Some(shell) = &case.shell {
                let u = shell
                    .translations_mm
                    .get(node)
                    .ok_or("Результаты относятся к другой сетке")?;
                let r = shell
                    .rotations_rad
                    .get(node)
                    .ok_or("Результаты относятся к другой сетке")?;
                Ok([u[0] / 1000., u[1] / 1000., u[2] / 1000., r[0], r[1], r[2]])
            } else {
                let w = *case
                    .w_mm
                    .get(node)
                    .ok_or("Результаты относятся к другой сетке")?;
                let r = case
                    .rotations_rad
                    .get(node)
                    .ok_or("Результаты относятся к другой сетке")?;
                Ok([0., 0., -w / 1000., r[0], r[1], r[2]])
            }
        })?;
        q[3 * i..3 * i + 3].copy_from_slice(&six[..3]);
        for a in 0..3 {
            for &(d, w) in &rotations[i][a] {
                q[d] = six[3 + a] * w;
            }
        }
    }
    Ok(q)
}

fn beam_actions(
    scene: &Scene,
    settings: &Settings,
    cases: &[CaseResult],
    nonlinear: Option<&NonlinearResult>,
    weights: &[(u64, f64)],
    i: usize,
) -> Result<Vec<NodalAction>, String> {
    let geometry = scene.beams.get(i).ok_or("Выбранный КЭ отсутствует")?;
    let section = settings
        .columns
        .get(&geometry.id)
        .or_else(|| settings.beams.get(&geometry.id))
        .unwrap_or(&geometry.section)
        .clone();
    let kernel = super::super::beam::Element::spatial_with_theory(
        scene.xyz[geometry.nodes[0]],
        scene.xyz[geometry.nodes[1]],
        section,
        settings.beam_theory,
    )?;
    let [x, y, z] = kernel.basis;
    let (sin, cos) = geometry.roll_angle_rad.sin_cos();
    let basis = [
        x,
        std::array::from_fn(|a| cos * y[a] + sin * z[a]),
        std::array::from_fn(|a| -sin * y[a] + cos * z[a]),
    ];
    let arm = geometry.rigid_arm(&scene.xyz)?.map(|v| v / 1000.);
    let mut out = vec![];
    for end in 0..2 {
        let values = weighted_values(cases, nonlinear, weights, |case| {
            let f = case
                .shell
                .as_ref()
                .and_then(|s| s.beam_forces.get(i))
                .ok_or("Нет пространственных результатов выбранного КЭ")?;
            if f.id != geometry.id {
                return Err("Результаты относятся к другой сетке".into());
            }
            Ok(f.ends[end])
        })?;
        let [n, mx, my, mz, qy, qz] = values;
        let (force, moment) = if end == 0 {
            ([-n, -qy, -qz], [-mx, my, -mz])
        } else {
            ([n, qy, qz], [mx, -my, mz])
        };
        let force_kn = std::array::from_fn(|a| (0..3).map(|b| basis[b][a] * force[b]).sum());
        let eccentric = cross(arm, force_kn);
        let moment_knm = std::array::from_fn(|a| {
            eccentric[a] + (0..3).map(|b| basis[b][a] * moment[b]).sum::<f64>()
        });
        out.push(NodalAction {
            node: geometry.nodes[end],
            force_kn,
            moment_knm,
        });
    }
    Ok(out)
}

/// Inspector contract: use solved input/settings and a meshed Scene in exactly
/// solver physical order. Viewer material placeholders are intentionally ignored:
/// spatial surface material is read back from the saved solved FE properties.
pub fn nodal_actions(
    mesh: &Mesh,
    scene: &Scene,
    all: &[Contour],
    load_cases: &[LoadCase],
    materials: &BTreeMap<u64, Material>,
    kind: ElementType,
    settings: &Settings,
    g: f64,
    step: f64,
    cases: &[CaseResult],
    nonlinear: Option<&NonlinearResult>,
    weights: &[(u64, f64)],
    element: PhysicalElement,
) -> Result<Vec<NodalAction>, String> {
    if !step.is_finite() || step <= 0. || !g.is_finite() || g <= 0. {
        return Err("Некорректный шаг сетки или g".into());
    }
    let selected = match element {
        PhysicalElement::Beam(i) => {
            return beam_actions(scene, settings, cases, nonlinear, weights, i)
        }
        PhysicalElement::Surface(i) => i,
    };
    if kind == ElementType::MindlinCr {
        return Err("P2/CR: дополнительные перемещения КЭ не сохранены; узловые усилия доступны для DK и MIT".into());
    }
    let surface = scene
        .surfaces
        .get(selected)
        .ok_or("Выбранный КЭ отсутствует")?;
    let solved = cases.iter().find_map(|c| c.shell.as_ref());
    let material = if let Some(saved) = solved {
        let f = saved
            .surface_forces
            .get(selected)
            .ok_or("Результаты относятся к другой сетке")?;
        if f.nodes != surface.nodes {
            return Err("Результаты относятся к другой сетке".into());
        }
        f.material
    } else {
        let geometry = super::super::prepare_cells(mesh, all, materials, step, g)?;
        let display = *surface.display.first().ok_or("Нет результатов оболочки")?;
        geometry
            .get(display)
            .ok_or("Результаты относятся к другой сетке")?
            .material
    };
    let (cell, rotations, ndof) = physical_cell(scene, selected, material, kind)?;
    let q = physical_displacement(&surface.nodes, &rotations, ndof, cases, nonlinear, weights)?;
    let mut internal = if let Some(base) = nonlinear {
        let q0 = physical_displacement(
            &surface.nodes,
            &rotations,
            ndof,
            cases,
            nonlinear,
            &base.weights,
        )?;
        let state = cell.nonlinear_state(&q0);
        cell.dofs
            .iter()
            .enumerate()
            .map(|(i, _)| {
                state.force[i]
                    + cell
                        .dofs
                        .iter()
                        .enumerate()
                        .map(|(j, &d)| state.tangent[i][j] * (q[d] - q0[d]))
                        .sum::<f64>()
            })
            .collect::<Vec<_>>()
    } else {
        cell.k
            .iter()
            .map(|row| row.iter().zip(&cell.dofs).map(|(k, &d)| k * q[d]).sum())
            .collect::<Vec<_>>()
    };
    let mut equivalent = vec![0.; ndof];
    if surface.display.is_empty() {
        // Building walls have no horizontal load-projection cells. The only
        // distributed action assigned to them by visit_loads is self-weight.
        let mut weight = 0.;
        for &(id, factor) in weights {
            let case = load_cases
                .iter()
                .find(|c| c.id == id)
                .ok_or_else(|| format!("Нет загружения {id}"))?;
            if case.kind == LoadType::SelfWeight {
                weight += factor;
            }
        }
        cell.pressure_into(
            [0., 0., -material.self_weight_kn_m2(g) * weight],
            |row, v| {
                for &(d, w) in row {
                    equivalent[d] += w * v;
                }
            },
        );
    } else {
        let index = geometry_index(mesh, step);
        let owner = scene
            .surfaces
            .iter()
            .enumerate()
            .flat_map(|(i, s)| s.display.iter().map(move |&d| (d, i)))
            .collect::<BTreeMap<_, _>>();
        let (point_nodes, _) = point_load_nodes(mesh, scene, all);
        for &(id, weight) in weights {
            if !weight.is_finite() {
                return Err("Нечисловой коэффициент загружения".into());
            }
            if weight == 0. {
                continue;
            }
            let case = load_cases
                .iter()
                .find(|c| c.id == id)
                .ok_or_else(|| format!("Нет загружения {id}"))?;
            visit_loads(
                mesh,
                scene,
                all,
                case,
                &index,
                &owner,
                &point_nodes,
                g,
                step,
                Some(selected),
                |i, p| surface_shape(scene, i, p),
                |event| {
                    match event {
                        LoadEvent::Point {
                            surface,
                            local,
                            force,
                            direct_node: false,
                            ..
                        } if surface == selected => {
                            cell.force_into(local, force.map(|v| v * weight), |row, v| {
                                for &(d, w) in row {
                                    equivalent[d] += w * v;
                                }
                            })
                        }
                        LoadEvent::Pressure { surface, force } if surface == selected => cell
                            .pressure_into(force.map(|v| v * weight), |row, v| {
                                for &(d, w) in row {
                                    equivalent[d] += w * v;
                                }
                            }),
                        LoadEvent::SelfWeight { surface } if surface == selected => cell
                            .pressure_into(
                                [0., 0., -material.self_weight_kn_m2(g) * weight],
                                |row, v| {
                                    for &(d, w) in row {
                                        equivalent[d] += w * v;
                                    }
                                },
                            ),
                        _ => {}
                    }
                    Ok(())
                },
            )?;
        }
    }
    for (i, &d) in cell.dofs.iter().enumerate() {
        internal[i] -= equivalent[d];
    }
    let mut physical = vec![0.; ndof];
    for (&d, v) in cell.dofs.iter().zip(internal) {
        physical[d] = v;
    }
    Ok(surface
        .nodes
        .iter()
        .enumerate()
        .map(|(i, &node)| NodalAction {
            node,
            force_kn: std::array::from_fn(|a| physical[3 * i + a]),
            moment_knm: std::array::from_fn(|a| {
                rotations[i][a].iter().map(|&(d, w)| physical[d] * w).sum()
            }),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan_trace::{
        loads::{LoadData, Magnitude},
        meshing::{Element, Node},
        model::Placement,
    };

    fn empty_mesh() -> Mesh {
        Mesh {
            building: None,
            nodes: vec![],
            quads: vec![],
            constrained_nodes: BTreeSet::new(),
            constrained_edges: BTreeSet::new(),
            elements: vec![],
            edges: vec![],
            support_boundary: BTreeMap::new(),
        }
    }
    fn saved_case(
        scene: &Scene,
        cells: &[Cell3],
        beams: &[BeamCell],
        q: &[f64],
        rotations: &[[Row; 3]],
        id: u64,
    ) -> CaseResult {
        CaseResult {
            punching: BTreeMap::new(),
            id,
            w_mm: vec![],
            rotations_rad: vec![],
            moments: vec![],
            shears: vec![],
            reaction_kn: vec![],
            loads_xy_kn_m2: vec![],
            loads_kn_m2: vec![],
            foundation_pressure_kn_m2: vec![],
            applied_kn: 0.,
            balance_kn: 0.,
            balance_m_knm: [0.; 2],
            relative_residual: 0.,
            shell: Some(Case {
                translations_mm: (0..scene.xyz.len())
                    .map(|i| std::array::from_fn(|a| q[3 * i + a] * 1000.))
                    .collect(),
                rotations_rad: rotations
                    .iter()
                    .map(|rows| std::array::from_fn(|a| value(&rows[a], q)))
                    .collect(),
                surface_forces: cells
                    .iter()
                    .map(|c| SurfaceForces {
                        nodes: c.surface.nodes.clone(),
                        support: c.surface.support,
                        axes: c.basis,
                        material: c.surface.material,
                        area: c.area() * 1e6,
                        moments: [0.; 3],
                        shears: [0.; 2],
                        membrane: [0.; 3],
                    })
                    .collect(),
                membrane: vec![],
                support_reactions_kn: BTreeMap::new(),
                restraint_groups: Default::default(),
                restrained_reactions_kn: vec![],
                plate_transfer_kn: vec![],
                beam_forces: beams
                    .iter()
                    .map(|b| {
                        b.kernel.recover(
                            b.geometry.id,
                            b.geometry.nodes.map(|n| [scene.xyz[n][0], scene.xyz[n][1]]),
                            std::array::from_fn(|i| value(&b.rows[i], q)),
                            [0.; 12],
                        )
                    })
                    .collect(),
            }),
        }
    }
    fn virtual_work(actions: &[NodalAction], variation: &[f64], rotations: &[[Row; 3]]) -> f64 {
        actions
            .iter()
            .map(|r| {
                (0..3)
                    .map(|a| {
                        r.force_kn[a] * variation[3 * r.node + a]
                            + r.moment_knm[a] * value(&rotations[r.node][a], variation)
                    })
                    .sum::<f64>()
            })
            .sum()
    }
    fn contour(id: u64, kind: Kind, points: Vec<Point>, q: f64) -> Contour {
        Contour {
            auxiliary_style: None,
            id,
            parent: None,
            kind,
            points,
            curves: vec![],
            name: String::new(),
            placement: Placement::default(),
            mesh_size_mm: 0.,
            column_angle: 0.,
            calculate_effective_length: false,
            restraint_mask: 4,
            use_foundation: false,
            foundation: None,
            grid: None,
            support_open: false,
            load: kind.is_load().then(|| LoadData {
                case_id: 1,
                magnitude: Magnitude {
                    value: q,
                    units: ForceUnits::KiloNewton,
                },
                direction: Default::default(),
                moment: false,
                additive: false,
                name: String::new(),
                mesh_constraint: false,
                closed: false,
            }),
            refinement: None,
        }
    }

    #[test]
    fn fe_actions_shell_virtual_work_matches_assembled_element_with_drilling_and_offsets() {
        for kind in [ElementType::Kirchhoff, ElementType::Mindlin] {
            for orientation in 0..3 {
                for quad in [false, true] {
                    let mut xyz = vec![
                        [0., 0., 0.],
                        [1700., 200., 0.],
                        [2100., 1500., 0.],
                        [100., 1300., 0.],
                    ];
                    for p in &mut xyz {
                        *p = match orientation {
                            0 => *p,
                            1 => [p[0], p[1] * 0.8, p[1] * 0.6],
                            _ => [p[0], 0., p[1]],
                        };
                    }
                    let material = Material {
                        e_mpa: 18765.,
                        nu: 0.17,
                        ..Material::default()
                    };
                    let mut scene = Scene {
                        xyz,
                        surfaces: vec![Surface {
                            rigid_z_mm: 123.,
                            nodes: if quad {
                                vec![0, 1, 2, 3]
                            } else {
                                vec![0, 1, 2]
                            },
                            material,
                            display: vec![],
                            support: (orientation == 2).then_some(7),
                        }],
                        ..Default::default()
                    };
                    // A vertical frame attached to a horizontal plate activates
                    // the actual solver's continuum-spin drilling constraint.
                    if orientation == 0 {
                        scene.xyz.push([0., 0., -3000.]);
                        scene.beams.push(BeamGeometry {
                            end_releases: [0; 2],
                            id: 19,
                            nodes: [4, 0],
                            section: super::super::super::beam::Section {
                                width_mm: 300.,
                                material,
                            },
                            roll_angle_rad: 0.23,
                            rigid_offset_mm: [40., -70.],
                        });
                    }
                    let (cells, beams, n, rotations) = build(&scene, kind).unwrap();
                    let q = (0..n)
                        .map(|i| ((i + 1) as f64 * 0.73).sin() * 2e-4)
                        .collect::<Vec<_>>();
                    let dq = (0..n)
                        .map(|i| ((i + 2) as f64 * 0.39).cos() * 3e-3)
                        .collect::<Vec<_>>();
                    let case = saved_case(&scene, &cells, &beams, &q, &rotations, 1);
                    let expected = cells[0]
                        .dofs
                        .iter()
                        .enumerate()
                        .map(|(i, &a)| {
                            dq[a]
                                * cells[0]
                                    .dofs
                                    .iter()
                                    .enumerate()
                                    .map(|(j, &b)| cells[0].k[i][j] * q[b])
                                    .sum::<f64>()
                        })
                        .sum::<f64>();
                    let mut viewer = scene.clone();
                    viewer.surfaces[0].material.e_mpa = 1.;
                    let actions = nodal_actions(
                        &empty_mesh(),
                        &viewer,
                        &[],
                        &[LoadCase::new(1)],
                        &BTreeMap::new(),
                        kind,
                        &Settings::default(),
                        10.,
                        800.,
                        &[case],
                        None,
                        &[(1, 1.)],
                        PhysicalElement::Surface(0),
                    )
                    .unwrap();
                    let got = virtual_work(&actions, &dq, &rotations);
                    assert!(
                        (got - expected).abs() < 1e-8 * (1. + expected.abs()),
                        "{kind:?} orientation{orientation} quad{quad}: {got} != {expected}"
                    );
                    let total_force = std::array::from_fn::<_, 3, _>(|a| {
                        actions.iter().map(|f| f.force_kn[a]).sum::<f64>()
                    });
                    let total_moment = std::array::from_fn::<_, 3, _>(|a| {
                        actions
                            .iter()
                            .map(|f| {
                                f.moment_knm[a]
                                    + cross(scene.xyz[f.node].map(|v| v / 1000.), f.force_kn)[a]
                            })
                            .sum::<f64>()
                    });
                    let magnitude = actions
                        .iter()
                        .flat_map(|f| f.force_kn.into_iter().chain(f.moment_knm))
                        .map(f64::abs)
                        .fold(1., f64::max);
                    assert!(total_force
                        .into_iter()
                        .chain(total_moment)
                        .all(|v| v.abs() < 1e-8 * magnitude));
                }
            }
        }
    }

    #[test]
    fn fe_actions_nonlinear_shell_uses_same_affine_tangent_and_offset_once() {
        let scene = Scene {
            xyz: vec![
                [0., 0., 0.],
                [2000., 0., 0.],
                [1900., 1300., 0.],
                [0., 1100., 0.],
            ],
            surfaces: vec![Surface {
                rigid_z_mm: 85.,
                nodes: vec![0, 1, 2, 3],
                material: Material::default(),
                display: vec![],
                support: None,
            }],
            ..Default::default()
        };
        for kind in [ElementType::Kirchhoff, ElementType::Mindlin] {
            let (cells, beams, n, rot) = build(&scene, kind).unwrap();
            let q0 = (0..n)
                .map(|i| ((i + 1) as f64 * 0.7).sin() * 0.03)
                .collect::<Vec<_>>();
            let q2 = (0..n)
                .map(|i| q0[i] + ((i + 2) as f64 * 0.35).cos() * 0.003)
                .collect::<Vec<_>>();
            let off = (0..n)
                .map(|i| ((i + 3) as f64 * 0.42).sin() * 0.004)
                .collect::<Vec<_>>();
            let cases = [
                saved_case(&scene, &cells, &beams, &q0, &rot, 1),
                saved_case(&scene, &cells, &beams, &q2, &rot, 2),
            ];
            let nonlinear = NonlinearResult {
                caption: String::new(),
                weights: vec![(1, 1.)],
                steps: 1,
                iterations: 1,
                offset: Box::new(saved_case(&scene, &cells, &beams, &off, &rot, u64::MAX)),
            };
            let weights = [(1, -0.2), (2, 1.4)];
            let q = (0..n)
                .map(|i| off[i] - 0.2 * (q0[i] - off[i]) + 1.4 * (q2[i] - off[i]))
                .collect::<Vec<_>>();
            let state = cells[0].nonlinear_state(&q0);
            let dq = (0..n)
                .map(|i| ((i + 1) as f64 * 0.29).sin() * 0.02)
                .collect::<Vec<_>>();
            let expected = cells[0]
                .dofs
                .iter()
                .enumerate()
                .map(|(i, &a)| {
                    dq[a]
                        * (state.force[i]
                            + cells[0]
                                .dofs
                                .iter()
                                .enumerate()
                                .map(|(j, &b)| state.tangent[i][j] * (q[b] - q0[b]))
                                .sum::<f64>())
                })
                .sum::<f64>();
            let actions = nodal_actions(
                &empty_mesh(),
                &scene,
                &[],
                &[LoadCase::new(1), LoadCase::new(2)],
                &BTreeMap::new(),
                kind,
                &Settings::default(),
                10.,
                800.,
                &cases,
                Some(&nonlinear),
                &weights,
                PhysicalElement::Surface(0),
            )
            .unwrap();
            let got = virtual_work(&actions, &dq, &rot);
            assert!(
                (got - expected).abs() < 1e-8 * (1. + expected.abs()),
                "{kind:?}: {got} != {expected}"
            );
        }
    }

    #[test]
    fn fe_actions_shared_edge_load_ownership_matches_complete_rhs_and_self_weight() {
        let xyz = vec![
            [0., 0., 0.],
            [1000., 0., 0.],
            [1000., 1000., 0.],
            [2000., 1000., 0.],
        ];
        let material = Material::default();
        let scene = Scene {
            xyz: xyz.clone(),
            surfaces: vec![
                Surface {
                    rigid_z_mm: 0.,
                    nodes: vec![0, 1, 2],
                    material,
                    display: vec![0],
                    support: None,
                },
                Surface {
                    rigid_z_mm: 0.,
                    nodes: vec![1, 3, 2],
                    material,
                    display: vec![1],
                    support: None,
                },
            ],
            ..Default::default()
        };
        let mut mesh = empty_mesh();
        mesh.nodes = xyz
            .iter()
            .enumerate()
            .map(|(i, p)| Node {
                id: i as u64 + 1,
                xy: [p[0], p[1]],
            })
            .collect();
        mesh.elements = vec![
            Element {
                id: 1,
                nodes: [0, 1, 2],
                supports: vec![],
            },
            Element {
                id: 2,
                nodes: [1, 3, 2],
                supports: vec![],
            },
        ];
        let mut all = vec![
            contour(10, Kind::LoadPoint, vec![[1000., 500.]], 7.),
            contour(11, Kind::LoadLine, vec![[1000., 0.], [1000., 1000.]], 3.),
            contour(
                12,
                Kind::LoadArea,
                vec![[0., 0.], [2000., 0.], [2000., 1000.], [0., 1000.]],
                5.,
            ),
        ];
        let mut weaker = all[2].clone();
        weaker.id = 13;
        weaker.load.as_mut().unwrap().magnitude.value = 2.;
        all.push(weaker);
        let mut additive = all[2].clone();
        additive.id = 14;
        additive.load.as_mut().unwrap().magnitude.value = 1.;
        additive.load.as_mut().unwrap().additive = true;
        all.push(additive);
        let mut load = LoadCase::new(1);
        load.kind = LoadType::SelfWeight;
        for kind in [ElementType::Kirchhoff, ElementType::Mindlin] {
            let (cells, beams, n, rot) = build(&scene, kind).unwrap();
            let index = geometry_index(&mesh, 800.);
            let geometry = mesh
                .elements
                .iter()
                .map(|e| {
                    let xy = e.nodes.map(|n| mesh.nodes[n].xy.map(|v| v / 1000.));
                    super::super::super::Cell {
                        triangle: Triangle::new(xy).unwrap(),
                        nodes: e.nodes,
                        material,
                        bbox: bbox(&xy),
                    }
                })
                .collect::<Vec<_>>();
            let original_index = Index::new(&geometry, 0.8);
            for bounds in [
                [0., 0., 2., 1.],
                [1., 0.5, 1., 0.5],
                [-1., -1., 3., 2.],
                [2., 2., 4., 4.],
                [0.2, 0.2, 0.4, 0.4],
            ] {
                assert_eq!(index.query(bounds, 2), original_index.query(bounds, 2));
            }
            let owner = BTreeMap::from([(0, 0), (1, 1)]);
            let prepared = prepare_load(
                &mesh,
                &[],
                &scene,
                &cells,
                &beams,
                &rot,
                &BTreeMap::new(),
                &all,
                &load,
                &index,
                &owner,
                10.,
                800.,
                n,
                false,
            )
            .unwrap();
            let case = saved_case(&scene, &cells, &beams, &vec![0.; n], &rot, 1);
            let mut total = vec![[0.; 3]; scene.xyz.len()];
            let mut per_surface = vec![];
            for i in 0..2 {
                let actions = nodal_actions(
                    &mesh,
                    &scene,
                    &all,
                    &[load.clone()],
                    &BTreeMap::new(),
                    kind,
                    &Settings::default(),
                    10.,
                    800.,
                    &[case.clone()],
                    None,
                    &[(1, 1.)],
                    PhysicalElement::Surface(i),
                )
                .unwrap();
                per_surface.push(actions.iter().map(|a| a.force_kn[2]).sum::<f64>());
                for a in actions {
                    for axis in 0..3 {
                        total[a.node][axis] += a.force_kn[axis];
                    }
                }
            }
            for node in 0..scene.xyz.len() {
                for a in 0..3 {
                    assert!((total[node][a] + prepared.f[3 * node + a]).abs() < 1e-10);
                }
            }
            let pressure = 6. + material.self_weight_kn_m2(10.);
            assert!((per_surface[0] - (10. + 0.5 * pressure)).abs() < 1e-10);
            assert!(
                (per_surface[1] - 0.5 * pressure).abs() < 1e-10,
                "shared-edge point/line must not jump into selected second FE"
            );
        }
    }

    #[test]
    fn fe_actions_beam_saved_ends_preserve_roll_arm_and_affine_combination() {
        let material = Material {
            thickness_mm: 470.,
            ..Material::default()
        };
        let scene = Scene {
            xyz: vec![[200., -300., 100.], [2000., 1200., 2300.]],
            beams: vec![BeamGeometry {
                end_releases: [0; 2],
                id: 51,
                nodes: [0, 1],
                section: super::super::super::beam::Section {
                    width_mm: 230.,
                    material,
                },
                roll_angle_rad: 0.43,
                rigid_offset_mm: [80., -120.],
            }],
            ..Default::default()
        };
        for theory in super::super::super::beam::Theory::ALL {
            let settings = Settings {
                beam_theory: theory,
                ..Default::default()
            };
            let (_, beams, n, rot) =
                build_with_rigid(&scene, ElementType::Mindlin, theory, &[], &BTreeMap::new())
                    .unwrap();
            let make = |scale: f64| {
                (0..n)
                    .map(|i| ((i + 1) as f64 * 0.54).sin() * 0.003 * scale)
                    .collect::<Vec<_>>()
            };
            let q1 = make(1.);
            let q2 = make(1.3);
            let off = make(0.2);
            let cases = [
                saved_case(&scene, &[], &beams, &q1, &rot, 1),
                saved_case(&scene, &[], &beams, &q2, &rot, 2),
            ];
            let nonlinear = NonlinearResult {
                caption: String::new(),
                weights: vec![(1, 1.)],
                steps: 1,
                iterations: 1,
                offset: Box::new(saved_case(&scene, &[], &beams, &off, &rot, u64::MAX)),
            };
            let weights = [(1, -0.2), (2, 1.4)];
            let q = (0..n)
                .map(|i| off[i] - 0.2 * (q1[i] - off[i]) + 1.4 * (q2[i] - off[i]))
                .collect::<Vec<_>>();
            let variation = make(0.7);
            let b = &beams[0];
            let expected = b
                .dofs
                .iter()
                .enumerate()
                .map(|(i, &a)| {
                    variation[a]
                        * b.dofs
                            .iter()
                            .enumerate()
                            .map(|(j, &d)| b.k[i][j] * q[d])
                            .sum::<f64>()
                })
                .sum::<f64>();
            let actions = nodal_actions(
                &empty_mesh(),
                &scene,
                &[],
                &[],
                &BTreeMap::new(),
                ElementType::Mindlin,
                &settings,
                10.,
                800.,
                &cases,
                Some(&nonlinear),
                &weights,
                PhysicalElement::Beam(0),
            )
            .unwrap();
            assert!(
                (virtual_work(&actions, &variation, &rot) - expected).abs()
                    < 1e-8 * (1. + expected.abs())
            );
        }
    }
    #[test]
    fn fe_actions_flat_plate_rotation_signs_match_native_dk_and_mit_kernels() {
        let xyz = vec![[0., 0., 0.], [2000., 0., 0.], [0., 1000., 0.]];
        let material = Material {
            e_mpa: 24123.,
            ..Default::default()
        };
        let scene = Scene {
            xyz: xyz.clone(),
            surfaces: vec![Surface {
                rigid_z_mm: 0.,
                nodes: vec![0, 1, 2],
                material,
                display: vec![0],
                support: None,
            }],
            ..Default::default()
        };
        let mut mesh = empty_mesh();
        mesh.nodes = xyz
            .iter()
            .enumerate()
            .map(|(i, p)| Node {
                id: i as u64 + 1,
                xy: [p[0], p[1]],
            })
            .collect();
        mesh.elements = vec![Element {
            id: 1,
            nodes: [0, 1, 2],
            supports: vec![],
        }];
        let all = [contour(
            1,
            Kind::Slab,
            vec![[0., 0.], [2000., 0.], [0., 1000.]],
            0.,
        )];
        let materials = BTreeMap::from([(1, material)]);
        let plate_q = std::array::from_fn::<_, 9, _>(|i| ((i + 1) as f64 * 0.3).sin() * 2e-4);
        for kind in [ElementType::Kirchhoff, ElementType::Mindlin] {
            let (cells, beams, n, rot) = build(&scene, kind).unwrap();
            let mut case = saved_case(&scene, &cells, &beams, &vec![0.; n], &rot, 1);
            case.shell = None;
            case.w_mm = (0..3).map(|i| plate_q[3 * i] * 1000.).collect();
            case.rotations_rad = (0..3)
                .map(|i| [-plate_q[3 * i + 2], plate_q[3 * i + 1], 0.])
                .collect();
            let xy = [[0., 0.], [2., 0.], [0., 1.]];
            let k = if kind == ElementType::Kirchhoff {
                Triangle::new(xy).unwrap().stiffness(material)
            } else {
                super::super::super::mitc3::Tri3::new(xy)
                    .unwrap()
                    .stiffness(material)
            };
            let r = std::array::from_fn::<_, 9, _>(|i| {
                (0..9).map(|j| k[i][j] * plate_q[j]).sum::<f64>()
            });
            let actions = nodal_actions(
                &mesh,
                &scene,
                &all,
                &[LoadCase::new(1)],
                &materials,
                kind,
                &Settings::default(),
                10.,
                800.,
                &[case.clone()],
                None,
                &[(1, 1.)],
                PhysicalElement::Surface(0),
            )
            .unwrap();
            for (i, a) in actions.iter().enumerate() {
                for (got, want) in [
                    (a.force_kn[2], -r[3 * i]),
                    (a.moment_knm[0], -r[3 * i + 2]),
                    (a.moment_knm[1], r[3 * i + 1]),
                ] {
                    assert!(
                        (got - want).abs() < 1e-8 * (1. + want.abs()),
                        "{kind:?} node{i}: {got} != {want}"
                    );
                }
            }
            assert!(nodal_actions(
                &mesh,
                &scene,
                &all,
                &[LoadCase::new(1)],
                &materials,
                ElementType::MindlinCr,
                &Settings::default(),
                10.,
                800.,
                &[case],
                None,
                &[(1, 1.)],
                PhysicalElement::Surface(0)
            )
            .unwrap_err()
            .contains("P2/CR"));
        }
    }
    #[test]
    fn fe_actions_exact_nodal_z_force_is_external_but_line_quadrature_remains_element_load() {
        use crate::plan_trace::{
            building_mesh::{Data, Layout, Level},
            meshing::Quad,
        };
        for quad in [false, true] {
            for building in [false, true] {
                let material = Material::default();
                let xyz = vec![
                    [0., 0., 0.],
                    [1000., 0., 0.],
                    [1000., 1000., 0.],
                    [2000., 1000., 0.],
                ];
                let mut scene = Scene {
                    xyz: xyz.clone(),
                    ..Default::default()
                };
                let face = |nodes: Vec<usize>, display: Vec<usize>| Surface {
                    rigid_z_mm: 0.,
                    nodes,
                    material,
                    display,
                    support: None,
                };
                scene.surfaces = if quad {
                    vec![face(vec![0, 1, 3, 2], vec![0, 1])]
                } else {
                    vec![face(vec![0, 1, 2], vec![0]), face(vec![1, 3, 2], vec![1])]
                };
                let loaded = if quad { 2 } else { 1 }; // Fourth physical quad corner is outside display triangle0.
                let xy = [xyz[loaded][0], xyz[loaded][1]];
                let mut mesh = empty_mesh();
                mesh.nodes = xyz
                    .iter()
                    .enumerate()
                    .map(|(i, p)| Node {
                        id: i as u64 + 1,
                        xy: [p[0], p[1]],
                    })
                    .collect();
                mesh.elements = vec![
                    Element {
                        id: 1,
                        nodes: [0, 1, 2],
                        supports: vec![],
                    },
                    Element {
                        id: 2,
                        nodes: [1, 3, 2],
                        supports: vec![],
                    },
                ];
                if quad {
                    mesh.elements = vec![
                        Element {
                            id: 1,
                            nodes: [0, 1, 3],
                            supports: vec![],
                        },
                        Element {
                            id: 2,
                            nodes: [0, 3, 2],
                            supports: vec![],
                        },
                    ];
                    mesh.quads = vec![Quad {
                        id: 1,
                        nodes: [0, 1, 3, 2],
                        display_triangles: [1, 2],
                        diagonal: [0, 3],
                    }];
                }
                if building {
                    mesh.building = Some(Box::new(Data {
                        wall_mesh_step: 0.,
                        wall_mesh: None,
                        wall_quads: vec![],
                        wall_quad_options: Default::default(),
                        joint_alignment: Default::default(),
                        rigid_alignment: Default::default(),
                        contacts: vec![],
                        rigid_links: vec![],
                        layout: Layout {
                            levels: vec![Level {
                                id: 1,
                                z: 0.,
                                top: 3000.,
                            }],
                            owners: BTreeMap::from([(1, 1), (10, 1), (11, 1)]),
                            legacy_wall_extent: None,
                        },
                        z: vec![0.; 4],
                        node_floors: vec![1; 4],
                        element_floors: vec![1; 2],
                        element_slabs: vec![1; 2],
                        walls: vec![],
                        beams: vec![],
                    }));
                }
                let slab = contour(
                    1,
                    Kind::Slab,
                    vec![[0., 0.], [2000., 0.], [2000., 1000.], [0., 1000.]],
                    0.,
                );
                let point = contour(10, Kind::LoadPoint, vec![xy], 7.);
                let line = contour(
                    11,
                    Kind::LoadLine,
                    vec![[xy[0], xy[1] - 500.], [xy[0], xy[1] + 500.]],
                    3.,
                );
                let materials = BTreeMap::from([(1, material)]);
                let case = LoadCase::new(1);
                for kind in [ElementType::Kirchhoff, ElementType::Mindlin] {
                    let (cells, beams, n, rot) = build(&scene, kind).unwrap();
                    let mut saved = saved_case(&scene, &cells, &beams, &vec![0.; n], &rot, 1);
                    if !building {
                        saved.shell = None;
                        saved.w_mm = vec![0.; 4];
                        saved.rotations_rad = vec![[0.; 3]; 4];
                    }
                    let owner = scene
                        .surfaces
                        .iter()
                        .enumerate()
                        .flat_map(|(i, s)| s.display.iter().map(move |&d| (d, i)))
                        .collect::<BTreeMap<_, _>>();
                    let index = geometry_index(&mesh, 2000.);
                    let point_sources = [slab.clone(), point.clone()];
                    let (point_nodes, _) = point_load_nodes(&mesh, &scene, &point_sources);
                    assert_eq!(point_nodes.contains_key(&10), building);
                    let prepared = prepare_load(
                        &mesh,
                        &[],
                        &scene,
                        &cells,
                        &beams,
                        &rot,
                        &point_nodes,
                        &point_sources,
                        &case,
                        &index,
                        &owner,
                        10.,
                        2000.,
                        n,
                        false,
                    )
                    .unwrap();
                    assert!((prepared.f[3 * loaded + 2] + 7.).abs() < 1e-12);
                    assert!(
                        (prepared.f[..3 * scene.xyz.len()]
                            .iter()
                            .skip(2)
                            .step_by(3)
                            .sum::<f64>()
                            + 7.)
                            .abs()
                            < 1e-12
                    );
                    assert!(
                        (super::super::super::cut_forces::net(0, 3 * loaded + 2, 0.) - 7.).abs()
                            < 1e-12,
                        "historical first-owner cut load must remain unchanged"
                    );
                    for i in 0..scene.surfaces.len() {
                        let actions = nodal_actions(
                            &mesh,
                            &scene,
                            &point_sources,
                            &[case.clone()],
                            &materials,
                            kind,
                            &Settings::default(),
                            10.,
                            2000.,
                            &[saved.clone()],
                            None,
                            &[(1, 1.)],
                            PhysicalElement::Surface(i),
                        )
                        .unwrap();
                        assert!(actions.iter().all(|a|a.force_kn.into_iter().chain(a.moment_knm).all(|v|v.abs()<1e-10)),"exact nodal force must not become an equivalent load of selected FE; quad{quad} building{building} {kind:?}");
                    }
                    assert!(
                        (super::super::super::cut_forces::net(0, 3 * loaded + 2, 0.) - 7.).abs()
                            < 1e-12,
                        "inspection must not modify the solver cut trace"
                    );
                    let line_sources = [slab.clone(), line.clone()];
                    let prepared = prepare_load(
                        &mesh,
                        &[],
                        &scene,
                        &cells,
                        &beams,
                        &rot,
                        &BTreeMap::new(),
                        &line_sources,
                        &case,
                        &index,
                        &owner,
                        10.,
                        2000.,
                        n,
                        false,
                    )
                    .unwrap();
                    // Half of this source line lies outside the mesh. Its
                    // covered 0.5 m carries 1.5 kN, regardless of interpolation
                    // or a coincident vertex; it is still an FE load.
                    assert!(
                        (prepared.f[..3 * scene.xyz.len()]
                            .iter()
                            .skip(2)
                            .step_by(3)
                            .sum::<f64>()
                            + 1.5)
                            .abs()
                            < 1e-12,
                        "integrate only the covered line, without collapsing it to a vertex"
                    );
                    for i in 0..scene.surfaces.len() {
                        let actions = nodal_actions(
                            &mesh,
                            &scene,
                            &line_sources,
                            &[case.clone()],
                            &materials,
                            kind,
                            &Settings::default(),
                            10.,
                            2000.,
                            &[saved.clone()],
                            None,
                            &[(1, 1.)],
                            PhysicalElement::Surface(i),
                        )
                        .unwrap();
                        let vertical = actions.iter().map(|a| a.force_kn[2]).sum::<f64>();
                        assert!(
                            (vertical - if i == 0 { 1.5 } else { 0. }).abs() < 1e-10,
                            "line quadrature remains an FE equivalent load across a vertex"
                        );
                    }
                }
            }
        }
    }
}
