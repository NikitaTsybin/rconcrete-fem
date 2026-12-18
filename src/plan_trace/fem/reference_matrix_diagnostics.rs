//! Test-only examination of the actual shell matrices. No production formulation
//! or solver tolerance is changed. The fixture is restricted to flat plates
//! without members, foundations or MPCs; assembly/build/load functions are native.
use super::*;

#[derive(serde::Serialize)]
pub(crate) struct Diagnostics {
    pub free_dofs: usize,
    pub raw_kappa_inf_estimate: f64,
    pub scaled_kappa_inf_estimate: f64,
    pub scaled_kappa_inf_exact_small: Option<f64>,
    pub normwise_backward_error: f64,
    pub componentwise_backward_error: f64,
    pub raw_normwise_backward_error: f64,
    pub raw_componentwise_backward_error: f64,
    pub raw_scaled_relative_solution_difference: f64,
    pub center_w_scaled_mm: f64,
    pub center_w_raw_mm: f64,
    pub bending_energy_knm: f64,
    pub shear_energy_knm: f64,
    pub half_external_work_knm: f64,
    pub shear_kernel: Option<serde_json::Value>,
}
type Entry = (usize, usize, f64);

pub(crate) fn beam_geometric_matrix(element: &super::super::beam::Element) -> [[f64; 12]; 12] {
    super::buckling_geometric::reference_beam_geometric(element, [1., 1.])
}

fn entries(a: &SparseColMat<usize, f64>) -> Vec<Entry> {
    (0..a.ncols())
        .flat_map(|j| {
            a.row_idx_of_col(j)
                .zip(a.val_of_col(j))
                .map(move |(i, v)| (i, j, *v))
        })
        .collect()
}
fn infinity_norm(a: &[Entry], n: usize) -> f64 {
    let mut sums = vec![0.; n];
    for &(i, j, v) in a {
        sums[i] += v.abs();
        if i != j {
            sums[j] += v.abs();
        }
    }
    sums.into_iter().fold(0., f64::max)
}
fn image(a: &[Entry], x: &[f64], absolute: bool) -> Vec<f64> {
    let mut y = vec![0.; x.len()];
    for &(i, j, v) in a {
        let coefficient = if absolute { v.abs() } else { v };
        y[i] += coefficient * x[j];
        if i != j {
            y[j] += coefficient * x[i];
        }
    }
    y
}
fn backward(a: &[Entry], x: &[f64], b: &[f64]) -> (f64, f64) {
    let residual = image(a, x, false)
        .into_iter()
        .zip(b)
        .map(|(a, b)| (a - b).abs())
        .collect::<Vec<_>>();
    let ax = image(a, &x.iter().map(|v| v.abs()).collect::<Vec<_>>(), true);
    let cw = residual
        .iter()
        .zip(ax.iter().zip(b))
        .map(|(r, (a, b))| r / (a + b.abs()).max(1e-300))
        .fold(0., f64::max);
    let norm = |x: &[f64]| x.iter().map(|v| v.abs()).fold(0., f64::max);
    (
        norm(&residual) / (infinity_norm(a, x.len()) * norm(x) + norm(b)).max(1e-300),
        cw,
    )
}
// Hager/Higham-style lower estimate, using unit-1-norm probes. Explicitly an
// estimate, not a certified forward-error bound. SPD gives ||A^-1||1=||A^-1||inf.
fn condition_estimate(norm: f64, n: usize, solve: impl Fn(&[f64]) -> Vec<f64>) -> f64 {
    let mut x = vec![1. / n as f64; n];
    let mut estimate = 0_f64;
    let mut previous = usize::MAX;
    for _ in 0..10 {
        let z = solve(&x);
        estimate = estimate.max(z.iter().map(|v| v.abs()).sum());
        let sign = z
            .iter()
            .map(|v| if *v >= 0. { 1. } else { -1. })
            .collect::<Vec<_>>();
        let y = solve(&sign);
        let j = (0..n)
            .max_by(|&a, &b| y[a].abs().total_cmp(&y[b].abs()))
            .unwrap();
        let scalar = y.iter().zip(&x).map(|(a, b)| a * b).sum::<f64>();
        if y[j].abs() <= scalar + 1e-14 * scalar.abs() || j == previous {
            break;
        }
        x.fill(0.);
        x[j] = 1.;
        previous = j;
    }
    let mut alternating = (0..n)
        .map(|i| (if i % 2 == 0 { 1. } else { -1. }) * (1. + i as f64 / n.max(2) as f64))
        .collect::<Vec<_>>();
    let total = alternating.iter().map(|v| v.abs()).sum::<f64>();
    alternating.iter_mut().for_each(|v| *v /= total);
    estimate = estimate.max(solve(&alternating).iter().map(|v| v.abs()).sum());
    norm * estimate
}

fn strain_energy<const N: usize>(q: &[f64], b: [[f64; N]; 3], d: [[f64; 3]; 3], area: f64) -> f64 {
    let k = b.map(|r| r.iter().zip(q).map(|(a, b)| a * b).sum::<f64>());
    0.5 * area
        * (0..3)
            .map(|i| (0..3).map(|j| k[i] * d[i][j] * k[j]).sum::<f64>())
            .sum::<f64>()
}
fn component_energies(cell: &Cell3, q: &[f64]) -> (f64, f64) {
    let u = cell.bend.iter().map(|r| value(r, q)).collect::<Vec<_>>();
    let m = cell.surface.material;
    let d = m.d();
    let s = (5. / 6.) * m.e_mpa * 1000. / (2. * (1. + m.nu)) * m.thickness_mm / 1000.;
    let mut bending = 0.;
    let mut shear = 0.;
    match &cell.kernel {
        Kernel::Dkt(t, assumed) => {
            for l in [
                [2. / 3., 1. / 6., 1. / 6.],
                [1. / 6., 2. / 3., 1. / 6.],
                [1. / 6., 1. / 6., 2. / 3.],
            ] {
                let b = assumed.as_ref().map_or_else(|| t.b(l), |a| a.bending());
                bending += strain_energy(&u, b, d, t.area / 3.);
                if let Some(a) = assumed {
                    let gamma = a
                        .shear(l)
                        .map(|r| r.iter().zip(&u).map(|(a, b)| a * b).sum::<f64>());
                    shear += 0.5 * s * t.area / 3. * (gamma[0] * gamma[0] + gamma[1] * gamma[1]);
                }
            }
        }
        Kernel::Quad(QuadKernel::Mindlin(a)) => {
            let h = 1. / 3_f64.sqrt();
            for p in [[-h, -h], [h, -h], [h, h], [-h, h]] {
                let area = a.sample(p).unwrap().det;
                bending += strain_energy(&u, a.bending(p), d, area);
                let gamma = a
                    .shear(p)
                    .map(|r| r.iter().zip(&u).map(|(a, b)| a * b).sum::<f64>());
                shear += 0.5 * s * area * (gamma[0] * gamma[0] + gamma[1] * gamma[1]);
            }
        }
        Kernel::Quad(QuadKernel::Kirchhoff(_)) => {
            unreachable!("DKQ is not in this thin-plate study")
        }
    }
    (bending, shear)
}

fn shear_kernel(
    cells: &[Cell3],
    projection: &[Row],
    map: &[usize],
    free: usize,
) -> Result<serde_json::Value, String> {
    let active = cells
        .iter()
        .flat_map(|c| {
            c.bend.iter().flat_map(|r| {
                r.iter()
                    .flat_map(|(d, _)| projection[*d].iter().map(|(p, _)| map[*p]))
            })
        })
        .collect::<BTreeSet<_>>();
    let active = active
        .into_iter()
        .filter(|&i| i != usize::MAX)
        .collect::<Vec<_>>();
    let n = active.len();
    let local = active
        .iter()
        .enumerate()
        .map(|(i, &d)| (d, i))
        .collect::<BTreeMap<_, _>>();
    let mut matrix = Mat::<f64>::zeros(n, n);
    for cell in cells {
        let m = cell.surface.material;
        let s = (5. / 6.) * m.e_mpa * 1000. / (2. * (1. + m.nu)) * m.thickness_mm / 1000.;
        let mut add = |gamma: Vec<Vec<f64>>, area: f64| {
            for row in gamma {
                let mut reduced = vec![0.; free];
                for (coefficient, bend) in row.iter().zip(&cell.bend) {
                    for &(d, a) in bend {
                        for &(p, b) in &projection[d] {
                            if map[p] != usize::MAX {
                                reduced[map[p]] += coefficient * a * b;
                            }
                        }
                    }
                }
                for (&a, &i) in &local {
                    for (&b, &j) in &local {
                        matrix[(i, j)] += s * area * reduced[a] * reduced[b];
                    }
                }
            }
        };
        match &cell.kernel {
            Kernel::Dkt(t, Some(a)) => {
                for l in [
                    [2. / 3., 1. / 6., 1. / 6.],
                    [1. / 6., 2. / 3., 1. / 6.],
                    [1. / 6., 1. / 6., 2. / 3.],
                ] {
                    add(a.shear(l).map(|r| r.to_vec()).to_vec(), t.area / 3.);
                }
            }
            Kernel::Quad(QuadKernel::Mindlin(a)) => {
                let h = 1. / 3_f64.sqrt();
                for p in [[-h, -h], [h, -h], [h, h], [-h, h]] {
                    add(a.shear(p).map(|r| r.to_vec()).to_vec(), a.sample(p)?.det);
                }
            }
            _ => {}
        }
    }
    let scale = (0..n)
        .map(|i| {
            if matrix[(i, i)] > 0. {
                1. / matrix[(i, i)].sqrt()
            } else {
                1.
            }
        })
        .collect::<Vec<_>>();
    for i in 0..n {
        for j in 0..n {
            matrix[(i, j)] *= scale[i] * scale[j];
        }
    }
    let eigen = matrix
        .self_adjoint_eigen(Side::Lower)
        .map_err(|e| format!("shear eigen {e:?}"))?;
    let max = (0..n).map(|i| eigen.S()[i].abs()).fold(0., f64::max);
    let tolerance = (1e-10 * max).max(1e-14);
    let rank = (0..n).filter(|&i| eigen.S()[i] > tolerance).count();
    Ok(
        serde_json::json!({"bending_free_dofs":n,"shear_rank":rank,"shear_nullity":n-rank,
        "relative_eigenvalue_threshold":1e-10,"max_eigenvalue":max,
        "min_eigenvalue":(0..n).map(|i|eigen.S()[i]).fold(f64::INFINITY,f64::min)}),
    )
}

pub(crate) fn diagnose(
    mesh: &Mesh,
    all: &[Contour],
    materials: &BTreeMap<u64, Material>,
    case: &LoadCase,
    kind: ElementType,
    settings: &Settings,
    step: f64,
    center: usize,
    compute_kernel: bool,
) -> Result<Diagnostics, String> {
    let geometry = super::super::prepare_cells(mesh, all, materials, step, 10.)?;
    let scene = scene(
        mesh,
        &geometry.iter().map(|c| c.material).collect::<Vec<_>>(),
        settings,
        step,
        all,
    )?;
    let (point_nodes, moment_axes) = element_actions::point_load_nodes(mesh, &scene, all);
    let (cells, beams, ndof, rotations) =
        build_with_rigid(&scene, kind, settings.beam_theory, &[], &moment_axes)?;
    if !beams.is_empty()
        || all
            .iter()
            .any(|c| matches!(c.kind, Kind::RigidLink | Kind::Foundation))
    {
        return Err("plate diagnostic excludes beams/MPC/foundations".into());
    }
    let constrained = super::super::rigid::constrained_projection(
        ndof,
        &scene.xyz,
        &rotations,
        &[],
        &scene.fixed,
        &scene.fixed_rotations,
    )?;
    let projection = constrained.rows;
    let mut diagonal = vec![0.; ndof];
    for cell in &cells {
        for (i, &d) in cell.dofs.iter().enumerate() {
            diagonal[d] += cell.k[i][i];
        }
    }
    let mut active = vec![false; ndof];
    for &(d, _) in projection.iter().flatten() {
        active[d] = true;
    }
    let mut map = vec![usize::MAX; ndof];
    let mut free = 0;
    for i in 0..ndof {
        if active[i] {
            if diagonal[i] <= 0. {
                return Err("zero diagnostic diagonal".into());
            }
            map[i] = free;
            free += 1;
        }
    }
    let scale = diagonal
        .iter()
        .map(|v| if *v > 0. { 1. / v.sqrt() } else { 1. })
        .collect::<Vec<_>>();
    let mut raw = vec![];
    let mut scaled = vec![];
    for cell in &cells {
        for (i, &a) in cell.dofs.iter().enumerate() {
            for (j, &b) in cell.dofs.iter().enumerate() {
                let k = cell.k[i][j];
                if k == 0. {
                    continue;
                }
                for &(p, u) in &projection[a] {
                    for &(q, v) in &projection[b] {
                        if map[p] <= map[q] {
                            raw.push(Triplet::new(map[p], map[q], u * k * v));
                            scaled.push(Triplet::new(
                                map[p],
                                map[q],
                                u * k * v * scale[p] * scale[q],
                            ));
                        }
                    }
                }
            }
        }
    }
    let a = SparseColMat::<usize, f64>::try_new_from_triplets(free, free, &raw)
        .map_err(|e| format!("raw assembly {e:?}"))?;
    let ad = SparseColMat::<usize, f64>::try_new_from_triplets(free, free, &scaled)
        .map_err(|e| format!("scaled assembly {e:?}"))?;
    drop(raw);
    drop(scaled);
    let ae = entries(&a);
    let ade = entries(&ad);
    let ar = a
        .sp_cholesky(Side::Upper)
        .map_err(|e| format!("unscaled factor {e:?}"))?;
    let ads = ad
        .sp_cholesky(Side::Upper)
        .map_err(|e| format!("scaled factor {e:?}"))?;
    let solve_raw = |b: &[f64]| {
        let x = ar.solve(Mat::from_fn(free, 1, |i, _| b[i]).as_ref());
        (0..free).map(|i| x[(i, 0)]).collect::<Vec<_>>()
    };
    let solve_scaled = |b: &[f64]| {
        let x = ads.solve(Mat::from_fn(free, 1, |i, _| b[i]).as_ref());
        (0..free).map(|i| x[(i, 0)]).collect::<Vec<_>>()
    };
    let owner = cells
        .iter()
        .enumerate()
        .flat_map(|(i, c)| c.surface.display.iter().map(move |&d| (d, i)))
        .collect();
    let index = Index::new(&geometry, step / 1000.);
    let prepared = prepare_load(
        mesh,
        &geometry,
        &scene,
        &cells,
        &beams,
        &rotations,
        &point_nodes,
        all,
        case,
        &index,
        &owner,
        10.,
        step,
        ndof,
        false,
    )?;
    let gathered = super::super::rigid::gather(&projection, &prepared.f);
    let mut b = vec![0.; free];
    let mut bd = vec![0.; free];
    for d in 0..ndof {
        if map[d] != usize::MAX {
            b[map[d]] = gathered[d];
            bd[map[d]] = gathered[d] * scale[d];
        }
    }
    let x_raw = solve_raw(&b);
    let xd = solve_scaled(&bd);
    let mut x_scaled = vec![0.; free];
    for d in 0..ndof {
        if map[d] != usize::MAX {
            x_scaled[map[d]] = xd[map[d]] * scale[d];
        }
    }
    let expand = |x: &[f64]| {
        let parent = (0..ndof)
            .map(|d| if map[d] == usize::MAX { 0. } else { x[map[d]] })
            .collect::<Vec<_>>();
        projection
            .iter()
            .map(|r| value(r, &parent))
            .collect::<Vec<_>>()
    };
    let q = expand(&x_scaled);
    let q_raw = expand(&x_raw);
    let (ub, us) = cells
        .iter()
        .map(|c| component_energies(c, &q))
        .fold((0., 0.), |(a, b), (c, d)| (a + c, b + d));
    let half_external = 0.5 * prepared.f.iter().zip(&q).map(|(a, b)| a * b).sum::<f64>();
    let (eta, cw) = backward(&ae, &x_scaled, &b);
    let (eta_raw, cw_raw) = backward(&ae, &x_raw, &b);
    let norm = |x: &[f64]| x.iter().map(|v| v.abs()).fold(0., f64::max);
    let gap = x_raw
        .iter()
        .zip(&x_scaled)
        .map(|(a, b)| (a - b).abs())
        .fold(0., f64::max)
        / norm(&x_scaled).max(1e-300);
    let scaled_norm = infinity_norm(&ade, free);
    let exact = if free <= 256 {
        let inverse = ads.solve(Mat::identity(free, free).as_ref());
        Some(
            scaled_norm
                * (0..free)
                    .map(|j| (0..free).map(|i| inverse[(i, j)].abs()).sum::<f64>())
                    .fold(0., f64::max),
        )
    } else {
        None
    };
    Ok(Diagnostics {
        free_dofs: free,
        raw_kappa_inf_estimate: condition_estimate(infinity_norm(&ae, free), free, solve_raw),
        scaled_kappa_inf_estimate: condition_estimate(scaled_norm, free, solve_scaled),
        scaled_kappa_inf_exact_small: exact,
        normwise_backward_error: eta,
        componentwise_backward_error: cw,
        raw_normwise_backward_error: eta_raw,
        raw_componentwise_backward_error: cw_raw,
        raw_scaled_relative_solution_difference: gap,
        center_w_scaled_mm: -q[3 * center + 2] * 1000.,
        center_w_raw_mm: -q_raw[3 * center + 2] * 1000.,
        bending_energy_knm: ub,
        shear_energy_knm: us,
        half_external_work_knm: half_external,
        shear_kernel: if compute_kernel {
            Some(shear_kernel(&cells, &projection, &map, free)?)
        } else {
            None
        },
    })
}
