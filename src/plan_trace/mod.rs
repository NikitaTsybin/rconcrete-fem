mod limits;
pub use mini_fem::geometry;
mod app;
mod cad_text;
mod dwg_import;
mod import;
mod pdf_page;
mod snap;
#[allow(dead_code)]
#[path = "../fem_shared/dxf.rs"]
mod source_dxf;
#[cfg(not(target_arch = "wasm32"))]
pub use app::run;
#[cfg(target_arch = "wasm32")]
pub(crate) use app::{lir_worker_read, lir_worker_recover};
#[cfg(all(target_arch = "wasm32", not(feature = "parallel-solver")))]
pub use app::{start_web, stop_web};
mod platform;

mod building_mesh;
mod grid;
mod loads;
mod mesh_backend;
mod mesh_pack;
mod meshing;
mod model;
mod quad_mesh;
mod sketch;
mod wall_openings;

#[path = "../fem_shared/color_picker.rs"]
mod color_picker;

mod fem;

#[allow(dead_code)]
#[path = "../fem_shared/color_scale.rs"]
mod color_scale;
mod result_scale;
#[allow(dead_code)]
#[path = "../fem_shared/scale_file.rs"]
mod scale_file;

mod load_combinations;

#[allow(dead_code)]
#[path = "../fem_shared/render_cache.rs"]
mod render_cache;

mod isofields;

mod underlay;

pub(crate) mod pdf_import;
mod pdf_tiles;
pub(crate) mod pdf_vector;
mod pdf_vector_cache;

mod stiffness;

pub(crate) mod reinforcement;
#[cfg(target_arch = "wasm32")]
mod web_worker;

mod scale_input;

mod lira_export;

#[cfg(test)]
#[allow(dead_code)]
#[path = "../lira.rs"]
mod lira_txt_reader;

#[cfg(target_arch = "wasm32")]
pub(crate) use app::solver_worker_run;

#[cfg(all(target_arch = "wasm32", feature = "parallel-solver"))]
pub(crate) fn solver_parallel_configure(channel: String, start: f64, limit: usize) {
    fem::progress::configure(channel, start, limit);
}

#[cfg(target_arch = "wasm32")]
pub(crate) use app::solver_worker_run_bytes;

mod columns;
mod rigid_links;

pub(super) mod foundation;

pub(super) mod intersections;

/// Test frames inspect shapes and input without a GPU texture consumer.
#[cfg(test)]
mod headless {
    use eframe::egui::{Context, FullOutput, RawInput, Ui};

    pub fn ui(ctx: &Context, input: RawInput, draw: impl FnMut(&mut Ui)) -> FullOutput {
        let mut frame = ctx.run_ui(input, draw);
        frame.textures_delta.clear();
        frame
    }

    pub fn pass(ctx: &Context, input: RawInput, draw: impl FnMut(&Context)) -> FullOutput {
        let mut frame = ctx.run_pass(input, draw);
        frame.textures_delta.clear();
        frame
    }
}
