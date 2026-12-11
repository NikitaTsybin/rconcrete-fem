//! Presentation of recovered member forces; no solver or force interpolation changes.
use super::*;
use crate::plan_trace::fem::{beam::Forces, shell};

#[derive(Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) enum Mode {
    #[default]
    Mosaic,
    Diagram,
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Options {
    pub mode: Mode,
    pub height_mm: f64,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            mode: Mode::Mosaic,
            height_mm: 1000.,
        }
    }
}
impl Options {
    pub fn enabled(self) -> bool {
        self.mode == Mode::Diagram
    }
    pub fn height(self) -> f64 {
        if self.height_mm.is_finite() {
            self.height_mm.clamp(10., 100_000.)
        } else {
            1000.
        }
    }
    pub fn signature(self) -> [u64; 2] {
        [self.enabled() as u64, self.height().to_bits()]
    }
    pub fn gain(self, range: [f64; 2]) -> f64 {
        let peak = range[0].abs().max(range[1].abs());
        if peak.is_finite() && peak > 1e-14 {
            self.height() / peak
        } else {
            0.
        }
    }
}

pub(super) fn active(app: &App) -> bool {
    app.beam_diagrams.enabled()
        && app.show_results
        && app.punching_view.is_none()
        && (17..=22).contains(&app.result_field)
}

fn ordinate_sign(component: usize) -> f64 {
    if matches!(component, 2 | 3) {
        -1.
    } else {
        1.
    }
}

/// Unfold out-of-plane bending onto the plan's perpendicular ordinate.
pub(super) fn plan_direction(points: [Point; 2], component: usize) -> Option<[f64; 3]> {
    let [a, b] = points;
    let length = (b[0] - a[0]).hypot(b[1] - a[1]);
    (length.is_finite() && length > 1e-8).then(|| {
        let sign = ordinate_sign(component);
        [
            -(b[1] - a[1]) / length * sign,
            (b[0] - a[0]) / length * sign,
            0.,
        ]
    })
}

/// Match the solver's rolled frame, then place bending moments on the tensile
/// side: sigma_x = -My*z/Iy - Mz*y/Iz in its engineering moment convention.
pub(super) fn direction(points: [[f64; 3]; 2], roll: f64, component: usize) -> Option<[f64; 3]> {
    let basis = frame(points, roll)?;
    Some(
        basis[if matches!(component, 0 | 1 | 2 | 5) {
            2
        } else {
            1
        }]
        .map(|v| v * ordinate_sign(component)),
    )
}

/// The same right-handed member frame as the spatial beam solver.
pub(super) fn frame(points: [[f64; 3]; 2], roll: f64) -> Option<[[f64; 3]; 3]> {
    if !roll.is_finite() {
        return None;
    }
    let d: [f64; 3] = std::array::from_fn(|i| points[1][i] - points[0][i]);
    let length = d.iter().map(|v| v * v).sum::<f64>().sqrt();
    if !length.is_finite() || length <= 1e-8 {
        return None;
    }
    let x = d.map(|v| v / length);
    let reference = if x[2].abs() < 0.95 {
        [0., 0., 1.]
    } else {
        [0., 1., 0.]
    };
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let y = cross(reference, x);
    let norm = y.iter().map(|v| v * v).sum::<f64>().sqrt();
    let y = y.map(|v| v / norm);
    let z = cross(x, y);
    let (s, c) = roll.sin_cos();
    Some([
        x,
        std::array::from_fn(|i| c * y[i] + s * z[i]),
        std::array::from_fn(|i| -s * y[i] + c * z[i]),
    ])
}

pub(super) fn endpoints(beam: &shell::BeamGeometry, scene: &shell::Scene) -> [[f64; 3]; 2] {
    let arm = beam.rigid_arm(&scene.xyz).unwrap_or([0.; 3]);
    beam.nodes
        .map(|n| std::array::from_fn(|i| scene.xyz[n][i] + arm[i]))
}

pub(super) fn point(
    points: [[f64; 3]; 2],
    t: f64,
    offset: [f64; 3],
    value: f64,
    gain: f64,
) -> [f64; 3] {
    std::array::from_fn(|i| {
        points[0][i] + t * (points[1][i] - points[0][i]) + offset[i] * value * gain
    })
}

/// Resolve sign changes before filling: a zero-crossing is two triangles,
/// never a self-intersecting quadrilateral across positive and negative lobes.
fn stations(force: &Forces, component: usize) -> Vec<f64> {
    let constant =
        !matches!(component, 2 | 3) && force.ends[0][component] == force.ends[1][component];
    let count = if constant {
        1
    } else if matches!(component, 2 | 3) {
        32
    } else {
        16
    };
    let mut ts = (0..=count)
        .map(|i| i as f64 / count as f64)
        .collect::<Vec<_>>();
    for i in 0..count {
        let (mut a, mut b) = (i as f64 / count as f64, (i + 1) as f64 / count as f64);
        let va = force.at(a)[component];
        let vb = force.at(b)[component];
        if !va.is_finite()
            || !vb.is_finite()
            || va == 0.
            || vb == 0.
            || va.is_sign_positive() == vb.is_sign_positive()
        {
            continue;
        }
        for _ in 0..40 {
            let mid = (a + b) * 0.5;
            if force.at(mid)[component].is_sign_positive() == va.is_sign_positive() {
                a = mid;
            } else {
                b = mid;
            }
        }
        ts.push((a + b) * 0.5);
    }
    ts.sort_by(f64::total_cmp);
    ts.dedup_by(|a, b| (*a - *b).abs() < 1e-10);
    ts
}

pub(super) fn patches(
    force: &Forces,
    component: usize,
    points: [[f64; 3]; 2],
    offset: [f64; 3],
    factor: f64,
    gain: f64,
    mut visit: impl FnMut([[f64; 3]; 4], f64),
) {
    let ts = stations(force, component);
    for t in ts.windows(2) {
        let [a, b] = [t[0], t[1]];
        let [va, vb] = [
            force.at(a)[component] * factor,
            force.at(b)[component] * factor,
        ];
        let mid = force.at((a + b) * 0.5)[component] * factor;
        if !va.is_finite() || !vb.is_finite() || !mid.is_finite() {
            continue;
        }
        visit(
            [
                point(points, a, offset, 0., gain),
                point(points, b, offset, 0., gain),
                point(points, b, offset, vb, gain),
                point(points, a, offset, va, gain),
            ],
            mid,
        );
    }
}

pub(super) fn append_world(
    app: &App,
    scene: &shell::Scene,
    draw: &object_visibility::DrawList,
    center: [f64; 3],
    extent: f64,
    range: Option<[f64; 2]>,
    faces: &mut Vec<spatial_depth::Vertex>,
    edges: &mut Vec<[spatial_depth::Vertex; 4]>,
) {
    if !active(app) {
        return;
    }
    let (Some(range), Some(shell)) = (range, app.selected_result().and_then(|r| r.shell.as_ref()))
    else {
        return;
    };
    let component = app.result_field - 17;
    let scale = &app.result_scales[app.result_field];
    let gain = app.beam_diagrams.gain(range);
    let factor = app.force_result_factor();
    for &index in &draw.beams {
        let beam = &scene.beams[index];
        let Some(force) = shell.beam_forces.get(index).filter(|f| f.id == beam.id) else {
            continue;
        };
        let points = endpoints(beam, scene);
        let Some(offset) = direction(points, beam.roll_angle_rad, component) else {
            continue;
        };
        patches(
            force,
            component,
            points,
            offset,
            factor,
            gain,
            |q, value| {
                let Some(ink) = scale.color(value, range) else {
                    return;
                };
                for tri in [[0, 1, 2], [0, 2, 3]] {
                    faces.extend(tri.map(|i| {
                        spatial_world::vertex(q[i], ink.gamma_multiply(0.52), center, extent)
                    }));
                }
                edges.extend(spatial_world::ribbon(
                    [q[3], q[2]],
                    ink,
                    1.6,
                    center,
                    extent,
                ));
            },
        );
        for t in [0., 0.5, 1.] {
            let value = force.at(t)[component] * factor;
            if let Some(ink) = scale.color(value, range) {
                edges.extend(spatial_world::ribbon(
                    [
                        point(points, t, offset, 0., gain),
                        point(points, t, offset, value, gain),
                    ],
                    ink,
                    1.,
                    center,
                    extent,
                ));
            }
        }
    }
}

impl App {
    pub(super) fn paint_beam_diagrams(&self, painter: &egui::Painter, rect: Rect) {
        let (Some(range), Some(shell)) = (
            self.result_range_cached(),
            self.selected_result().and_then(|r| r.shell.as_ref()),
        ) else {
            return;
        };
        let scale = &self.result_scales[self.result_field];
        let component = self.result_field - 17;
        let gain = self.beam_diagrams.gain(range);
        let factor = self.force_result_factor();
        for (_, force) in shell
            .beam_forces
            .iter()
            .enumerate()
            .filter(|(i, b)| self.fe_item_visible((1, *i)) && self.beam_result_visible(b.id))
        {
            if self.building.enabled && self.building.owner(force.id) != self.building.active {
                continue;
            }
            let [a, b] = force.points;
            let Some(offset) = plan_direction([a, b], component) else {
                continue;
            };
            let points = [a, b].map(|p| [p[0], p[1], 0.]);
            let screen = |p: [f64; 3]| self.camera.screen([p[0], p[1]], rect);
            let mut fill = egui::Mesh::default();
            patches(
                force,
                component,
                points,
                offset,
                factor,
                gain,
                |q, value| {
                    let Some(ink) = scale.color(value, range) else {
                        return;
                    };
                    let base = fill.vertices.len() as u32;
                    fill.vertices.extend(q.map(|p| egui::epaint::Vertex {
                        pos: screen(p),
                        uv: egui::epaint::WHITE_UV,
                        color: ink.gamma_multiply(0.52),
                    }));
                    fill.indices
                        .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
                },
            );
            painter.add(egui::Shape::mesh(fill));
            patches(
                force,
                component,
                points,
                offset,
                factor,
                gain,
                |q, value| {
                    if let Some(ink) = scale.color(value, range) {
                        painter.line_segment([screen(q[3]), screen(q[2])], Stroke::new(1.6, ink));
                    }
                },
            );
            painter.line_segment(
                [screen(points[0]), screen(points[1])],
                Stroke::new(1.2, Color32::LIGHT_GRAY),
            );
            for t in [0., 0.5, 1.] {
                let value = force.at(t)[component] * factor;
                if let Some(ink) = scale.color(value, range) {
                    painter.line_segment(
                        [
                            screen(point(points, t, offset, 0., gain)),
                            screen(point(points, t, offset, value, gain)),
                        ],
                        Stroke::new(1., ink),
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn force() -> Forces {
        Forces {
            id: 1,
            points: [[0., 0.], [6000., 0.]],
            length_m: 6.,
            ends: [[0.; 6]; 2],
            geometric_moments: None,
        }
    }
    #[test]
    fn quadratic_moment_uses_the_recovered_midspan_value_and_common_scale() {
        let mut f = force();
        f.ends[0][5] = -30.;
        f.ends[1][5] = 30.;
        let options = Options {
            mode: Mode::Diagram,
            height_mm: 1000.,
        };
        let mut peak = 0_f64;
        let points = [[0., 0., 0.], [6000., 0., 0.]];
        patches(
            &f,
            2,
            points,
            direction(points, 0., 2).unwrap(),
            1.,
            options.gain([0., 45.]),
            |q, _| {
                peak = peak.min(q[2][2]).min(q[3][2]);
            },
        );
        assert!((f.at(0.5)[2] - 45.).abs() < 1e-12);
        assert!((peak + 1000.).abs() < 1e-10);
        assert_eq!(f.at(0.)[2], 0.);
        assert_eq!(f.at(1.)[2], 0.);
        assert!((options.gain([0., 4.5]) * 0.1 - options.gain([0., 45.])).abs() < 1e-10);
    }
    #[test]
    fn sign_change_is_a_shared_zero_ordinate_without_crossed_fill() {
        let mut f = force();
        f.ends[0][0] = -2.;
        f.ends[1][0] = 4.;
        let ts = stations(&f, 0);
        assert!(ts.iter().any(|t| (t - 1. / 3.).abs() < 1e-10));
        patches(
            &f,
            0,
            [[0., 0., 0.], [6000., 0., 0.]],
            [0., 1., 0.],
            1.,
            1.,
            |q, _| {
                assert!(q[2][1] * q[3][1] >= -1e-10);
            },
        );
        f.ends = [[0.; 6]; 2];
        patches(
            &f,
            0,
            [[0., 0., 0.], [6000., 0., 0.]],
            [0., 1., 0.],
            1.,
            Options::default().gain([0., 0.]),
            |q, _| {
                assert!(q.iter().flatten().all(|v| v.is_finite()));
                assert!(q.iter().all(|p| p[1] == 0.));
            },
        );
    }
    #[test]
    fn inclined_and_vertical_diagrams_follow_the_solver_frame_and_roll() {
        for end in [[6000., 2000., 0.], [0., 0., 3000.], [4000., 500., 2500.]] {
            let points = [[0.; 3], end];
            let e = crate::plan_trace::fem::beam::Element::spatial(
                points[0],
                points[1],
                crate::plan_trace::fem::beam::Section {
                    material: Default::default(),
                    width_mm: 300.,
                },
            )
            .unwrap();
            let roll = 0.43_f64;
            let (s, c) = roll.sin_cos();
            for component in 0..6 {
                let expected: [f64; 3] = if matches!(component, 0 | 1 | 2 | 5) {
                    std::array::from_fn(|i| -s * e.basis[1][i] + c * e.basis[2][i])
                } else {
                    std::array::from_fn(|i| c * e.basis[1][i] + s * e.basis[2][i])
                };
                let expected =
                    expected.map(|v| v * if matches!(component, 2 | 3) { -1. } else { 1. });
                let actual = direction(points, roll, component).unwrap();
                assert!(actual
                    .iter()
                    .zip(expected)
                    .all(|(a, b)| (a - b).abs() < 1e-12));
            }
        }
        assert!(direction([[0.; 3]; 2], 0., 0).is_none());
    }
    #[test]
    fn bending_diagram_is_on_the_tensile_fibre_for_both_moment_signs() {
        use crate::plan_trace::fem::beam::{Element, Section};
        let points = [[0., 0., 0.], [6000., 0., 0.]];
        let e = Element::spatial(
            points[0],
            points[1],
            Section {
                material: Default::default(),
                width_mm: 300.,
            },
        )
        .unwrap();
        // Exact Euler-Bernoulli constant-curvature nodal fields, rather than
        // moments manufactured with the same sign rule as the renderer.
        for curvature in [-1e-4, 1e-4] {
            for (component, deflection, rotation, rotation_sign, fibre_axis) in
                [(2, 8, 10, -1., 2), (3, 7, 11, 1., 1)]
            {
                let mut q = [0.; 12];
                q[deflection] = curvature * e.length.powi(2) * 0.5;
                q[rotation] = rotation_sign * curvature * e.length;
                let moment = e.recover(1, [[0., 0.], [6000., 0.]], q, [0.; 12]).at(0.5)[component];
                assert!(moment * curvature > 0.);
                let side = direction(points, 0., component)
                    .unwrap()
                    .map(|v| v * moment.signum());
                let coordinate = side
                    .iter()
                    .zip(e.basis[fibre_axis])
                    .map(|(v, a)| v * a)
                    .sum::<f64>();
                let axial_strain = -curvature * coordinate;
                assert!(
                    axial_strain > 0.,
                    "diagram must lie on a fibre with tensile axial strain"
                );
                let plan_side = plan_direction([[0., 0.], [6000., 0.]], component).unwrap();
                assert_eq!(plan_side, [0., -1., 0.]);
            }
        }
        assert_eq!(direction(points, 0., 5).unwrap(), [0., 0., 1.]);
        assert_eq!(direction(points, 0., 4).unwrap(), [0., 1., 0.]);
        for component in [0, 1] {
            assert_eq!(direction(points, 0., component).unwrap(), [0., 0., 1.]);
        }
    }
    #[test]
    fn display_options_round_trip_and_old_projects_keep_mosaic() {
        let defaults: Options = serde_json::from_str("{}").unwrap();
        assert!(!defaults.enabled());
        let path = std::path::PathBuf::from(format!(
            "target/beam-diagrams-roundtrip-{}.slab.zip",
            std::process::id()
        ));
        let mut app = App::new_project();
        app.beam_diagrams = Options {
            mode: Mode::Diagram,
            height_mm: 750.,
        };
        app.write_soil_project(&path).unwrap();
        let mut restored = App::default();
        restored.load_project_path(path.clone()).unwrap();
        std::fs::remove_file(path).unwrap();
        assert!(restored.beam_diagrams.enabled());
        assert_eq!(restored.beam_diagrams.height(), 750.);
    }
}
