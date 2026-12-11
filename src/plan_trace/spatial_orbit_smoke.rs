//! Paired captures of the same views through the native FEM renderer.
use super::*;
use serde::Serialize;

const POSES: usize = 24;
const CAPTURES: [usize; 5] = [2, 8, 14, 19, 23];
const WARMUP: usize = 3;

#[derive(Serialize)]
struct Frame {
    pose: usize,
    mode: &'static str,
    scene_nodes: usize,
    visible_nodes: usize,
    hull_vertices: usize,
    full_projection: bool,
    preparation_ms: f64,
    canvas_ms: f64,
    rect: [f32; 4],
}

pub(super) struct Smoke {
    out: PathBuf,
    frame: usize,
    captures: usize,
    rows: Vec<Frame>,
}

impl Smoke {
    pub(super) fn use_hull(&self) -> bool {
        self.frame < WARMUP || (self.frame - WARMUP) / POSES > 0
    }

    fn pose(&self) -> usize {
        self.frame.saturating_sub(WARMUP) % POSES
    }

    pub(super) fn record(
        &mut self,
        rect: Rect,
        scene_nodes: usize,
        visible_nodes: usize,
        hull_vertices: usize,
        full_projection: bool,
        preparation: Duration,
        canvas: Duration,
    ) {
        if !(WARMUP..WARMUP + 2 * POSES).contains(&self.frame) {
            return;
        }
        self.rows.push(Frame {
            pose: self.pose(),
            mode: if self.use_hull() { "hull" } else { "full" },
            scene_nodes,
            visible_nodes,
            hull_vertices,
            full_projection,
            preparation_ms: preparation.as_secs_f64() * 1000.,
            canvas_ms: canvas.as_secs_f64() * 1000.,
            rect: [rect.min.x, rect.min.y, rect.max.x, rect.max.y],
        });
    }
}

impl App {
    pub(in crate::plan_trace::app) fn init_orbit_smoke(&mut self) {
        if let Some(out) = std::env::var_os("MINI_FEM_ORBIT_SMOKE") {
            let out = PathBuf::from(out);
            std::fs::create_dir_all(&out).expect("create orbit screenshot directory");
            self.spatial.enabled = false;
            self.spatial.orbit_smoke = Some(Smoke {
                out,
                frame: 0,
                captures: 0,
                rows: Vec::new(),
            });
        }
    }

    pub(in crate::plan_trace::app) fn orbit_smoke_pose(&mut self, ctx: &egui::Context) {
        let Some(state) = &self.spatial.orbit_smoke else {
            return;
        };
        if self.mesh_job.is_some() {
            return;
        }
        let mesh = self
            .fe_mesh
            .as_ref()
            .unwrap_or_else(|| panic!("{}", self.status));
        if state.frame == 0 {
            eprintln!(
                "{} мм · {} плановых узлов · {} КЭ",
                self.mesh_built_size,
                mesh.nodes.len(),
                mesh.elements.len()
            );
            self.spatial.enabled = true;
            self.show_mesh = true;
        }
        let pose = state.pose();
        self.spatial.yaw = -0.85 + pose as f64 * 0.23;
        self.spatial.pitch = if pose == 14 {
            std::f64::consts::FRAC_PI_2
        } else {
            0.74
        };
        self.spatial.zoom = if pose >= 17 { 1.75 } else { 1. };
        self.spatial.camera_busy_until = ctx.input(|i| i.time + 1.);
        if let Some(plane) = self.sections.planes.first_mut() {
            plane.enabled = (18..=21).contains(&pose);
            if plane.enabled {
                plane.kind = Some(sections::Kind::Xoy);
                plane.offset_mm = 25000.;
                plane.positive = true;
            }
        }
        self.show_load_values = pose >= 22;
    }

    pub(in crate::plan_trace::app) fn finish_orbit_smoke_frame(
        &mut self,
        ctx: &egui::Context,
    ) -> bool {
        let Some(state) = &mut self.spatial.orbit_smoke else {
            return false;
        };
        if self.fe_mesh.is_none() {
            ctx.request_repaint_after(Duration::from_millis(250));
            return true;
        }
        for event in ctx.input(|i| i.events.clone()) {
            if let egui::Event::Screenshot {
                image, user_data, ..
            } = event
            {
                let Some(name) = user_data
                    .data
                    .as_ref()
                    .and_then(|p| p.downcast_ref::<String>())
                else {
                    continue;
                };
                let mut bytes =
                    format!("P6\n{} {}\n255\n", image.size[0], image.size[1]).into_bytes();
                for p in &image.pixels {
                    bytes.extend_from_slice(&p.to_array()[..3]);
                }
                std::fs::write(state.out.join(name), bytes).expect("write orbit capture");
                state.captures += 1;
            }
        }
        if (WARMUP..WARMUP + 2 * POSES).contains(&state.frame) && CAPTURES.contains(&state.pose()) {
            let mode = if state.use_hull() { "hull" } else { "full" };
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::new(
                format!("{mode}-{:02}.ppm", state.pose()),
            )));
        }
        state.frame += 1;
        if state.captures == 2 * CAPTURES.len() {
            assert_eq!(state.rows.len(), 2 * POSES);
            let rows = serde_json::to_vec_pretty(&state.rows).unwrap();
            std::fs::write(state.out.join("frames.json"), rows).expect("write orbit timings");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else {
            assert!(
                state.frame <= WARMUP + 2 * POSES + 120,
                "missing orbit captures"
            );
            ctx.request_repaint();
        }
        true
    }
}
