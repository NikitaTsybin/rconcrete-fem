//! One instance per visible edge, expanded into an antialiased strip in screen pixels.
use super::*;

pub(in crate::plan_trace::app) struct Edges {
    origin: Point,
    lines: Vec<[[f32; 4]; 2]>,
}
impl Edges {
    pub(in crate::plan_trace::app) fn new(lines: impl Iterator<Item = [Point; 2]>) -> Self {
        let mut origin = None;
        let lines = lines
            .filter(|line| line.iter().flatten().all(|v| v.is_finite()))
            .map(|line| {
                let o = *origin.get_or_insert(line[0]);
                line.map(|p| split_point([p[0] - o[0], p[1] - o[1]]))
            })
            .collect();
        Self {
            origin: origin.unwrap_or_default(),
            lines,
        }
    }
}
struct EdgeGpu {
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    bind: wgpu::BindGroup,
    owner: std::sync::Weak<Edges>,
    buffers: Vec<(wgpu::Buffer, u32)>,
}
struct EdgeDraw {
    edges: Arc<Edges>,
    uniforms: [[f32; 4]; 5],
}
const EDGE_SHADER: &str = r#"
struct Camera { x:vec4<f32>, y:vec4<f32>, center:vec4<f32>, size:vec4<f32>, ink:vec4<f32> };
@group(0) @binding(0) var<uniform> camera:Camera;
struct Output { @builtin(position) position:vec4<f32>, @location(0) color:vec4<f32> };
fn project(p:vec4<f32>)->vec2<f32> {
    let d=(p.xy-camera.center.xy)+(p.zw-camera.center.zw);
    return vec2<f32>(dot(camera.x.xy,d),dot(camera.y.xy,d));
}
@vertex fn vs_main(@location(0) a:vec4<f32>, @location(1) b:vec4<f32>,
                   @builtin(vertex_index) vertex:u32)->Output {
    let p=project(a);
    let q=project(b);
    let pixels=(q-p)*camera.size.xy;
    let normal=vec2<f32>(pixels.y,-pixels.x)/max(length(pixels),0.00001);
    let strip=vertex/2u;
    let fringe=strip==0u || strip==3u;
    let side=select(-1.,1.,strip>=2u);
    let offset=side*(camera.size.z+select(0.,camera.size.w,fringe))*normal/camera.size.xy;
    var o:Output;
    o.position=vec4<f32>(select(p,q,vertex%2u==1u)+offset,0.,1.);
    o.color=select(camera.ink,vec4<f32>(0.),fringe);
    return o;
}
@fragment fn fs_gamma(v:Output)->@location(0) vec4<f32>{return v.color;}
@fragment fn fs_linear(v:Output)->@location(0) vec4<f32>{
    let low=v.color.rgb/12.92;
    let high=pow((v.color.rgb+vec3<f32>(0.055))/1.055,vec3<f32>(2.4));
    return vec4<f32>(select(high,low,v.color.rgb<vec3<f32>(0.04045)),v.color.a);
}
"#;
#[cfg(not(all(target_arch = "wasm32", feature = "parallel-solver")))]
pub(super) fn install(state: &egui_wgpu::RenderState) {
    let (pipeline, uniform, bind) =
        pipeline_2d(&state.device, state.target_format, EDGE_SHADER, true);
    state.renderer.write().callback_resources.insert(EdgeGpu {
        pipeline,
        uniform,
        bind,
        owner: Default::default(),
        buffers: vec![],
    });
}
pub(in crate::plan_trace::app) fn paint(
    painter: &egui::Painter,
    rect: Rect,
    camera: Camera,
    edges: Arc<Edges>,
) {
    if edges.lines.is_empty() || !rect.is_positive() {
        return;
    }
    let [x, y, center] = camera_transform(edges.origin, camera, rect);
    let (half, fringe, color) = drawing_flags::fe_edge_style(painter.ctx().pixels_per_point());
    let size = [rect.width() * 0.5, rect.height() * 0.5, half, fringe];
    let uniforms = [x, y, center, size, color];
    if uniforms.iter().flatten().all(|x| x.is_finite()) {
        painter.add(egui_wgpu::Callback::new_paint_callback(
            rect,
            EdgeDraw { edges, uniforms },
        ));
    }
}
impl egui_wgpu::CallbackTrait for EdgeDraw {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &egui_wgpu::ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(gpu) = resources.get_mut::<EdgeGpu>() else {
            return vec![];
        };
        if !gpu.owner.ptr_eq(&Arc::downgrade(&self.edges)) {
            gpu.buffers.clear();
            let count = (device.limits().max_buffer_size / 32).clamp(1, 1 << 20) as usize;
            for lines in self.edges.lines.chunks(count) {
                let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("2D FE edge instances"),
                    contents: bytemuck::cast_slice(lines),
                    usage: wgpu::BufferUsages::VERTEX,
                });
                gpu.buffers.push((buffer, lines.len() as u32));
            }
            gpu.owner = Arc::downgrade(&self.edges);
        }
        queue.write_buffer(&gpu.uniform, 0, bytemuck::cast_slice(&self.uniforms));
        vec![]
    }
    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        let Some(gpu) = resources.get::<EdgeGpu>() else {
            return;
        };
        pass.set_pipeline(&gpu.pipeline);
        pass.set_bind_group(0, &gpu.bind, &[]);
        for (buffer, count) in &gpu.buffers {
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..8, 0..*count);
        }
    }
}
