//! Screen-space FE strokes. Keep the same antialiasing profile as the plan,
//! with the endpoints transformed by the 3D camera and optional deformation.
use super::*;
use spatial_world::MeshEdge;

const MESH_SHADER: &str = r#"
struct MeshCamera {
    matrix:mat4x4<f32>, size:vec4<f32>, ink:vec4<f32>, deformation:vec4<f32>,
    planes:array<vec4<f32>,14>
};
@group(0) @binding(0) var<uniform> camera:MeshCamera;
struct Output {
    @builtin(position) position:vec4<f32>,
    @location(0) color:vec4<f32>,
    @location(1) clip_position:vec4<f32>
};
@vertex fn vs_main(@location(0) a:vec3<f32>, @location(1) b:vec3<f32>,
                   @location(2) da:vec3<f32>, @location(3) db:vec3<f32>,
                   @builtin(vertex_index) vertex:u32)->Output {
    let p=camera.matrix*vec4<f32>(a+da*camera.deformation.x,1.0);
    let q=camera.matrix*vec4<f32>(b+db*camera.deformation.x,1.0);
    let pixels=(q.xy-p.xy)*camera.size.xy;
    let normal=vec2<f32>(pixels.y,-pixels.x)/max(length(pixels),0.00001);
    let strip=vertex/2u;
    let fringe=strip==0u || strip==3u;
    let side=select(-1.,1.,strip>=2u);
    let offset=side*(camera.size.z+select(0.,camera.size.w,fringe))*normal/camera.size.xy;
    var o:Output;
    o.clip_position=select(p,q,vertex%2u==1u);
    o.position=o.clip_position+vec4<f32>(offset,-0.00002,0.);
    o.color=select(camera.ink,vec4<f32>(0.),fringe);
    return o;
}
@fragment fn fs_gamma(v:Output)->@location(0) vec4<f32>{
    if clipped(v.clip_position) {discard;}
    return v.color;
}
@fragment fn fs_linear(v:Output)->@location(0) vec4<f32>{
    if clipped(v.clip_position) {discard;}
    let low=v.color.rgb/12.92;
    let high=pow((v.color.rgb+vec3<f32>(0.055))/1.055,vec3<f32>(2.4));
    return vec4<f32>(select(high,low,v.color.rgb<vec3<f32>(0.04045)),v.color.a);
}
"#;

pub(super) struct MeshDraw {
    lines: Arc<Vec<MeshEdge>>,
    size: [f32; 4],
    ink: [f32; 4],
}
impl MeshDraw {
    pub(super) fn new(lines: Arc<Vec<MeshEdge>>, rect: Rect, ppp: f32) -> Option<Self> {
        if lines.is_empty() || !rect.is_positive() {
            return None;
        }
        let (half, fringe, ink) = drawing_flags::fe_edge_style(ppp);
        Some(Self {
            lines,
            size: [rect.width() * 0.5, rect.height() * 0.5, half, fringe],
            ink,
        })
    }
}

pub(super) struct MeshGpu {
    gpu: Gpu,
    owner: std::sync::Weak<Vec<MeshEdge>>,
}
impl MeshGpu {
    pub(super) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let gpu = make_gpu_layout(
            device,
            format,
            MESH_SHADER,
            &[0.; (7 + MAX_PLANES) * 4],
            true,
            wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<MeshEdge>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![
                    0=>Float32x3,1=>Float32x3,2=>Float32x3,3=>Float32x3
                ],
            },
            wgpu::PrimitiveTopology::TriangleStrip,
        );
        Self {
            gpu,
            owner: Default::default(),
        }
    }

    pub(super) fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, draw: &WorldDraw) {
        let Some(mesh) = &draw.mesh else {
            self.owner = Default::default();
            self.gpu.chunks.clear();
            return;
        };
        if !self.owner.ptr_eq(&Arc::downgrade(&mesh.lines)) {
            self.gpu.chunks.clear();
            let bytes = device.limits().max_buffer_size.min(32 * 1024 * 1024);
            let count = (bytes as usize / std::mem::size_of::<MeshEdge>()).max(1);
            for lines in mesh.lines.chunks(count) {
                let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("3D FE edge instances"),
                    contents: bytemuck::cast_slice(lines),
                    usage: wgpu::BufferUsages::VERTEX,
                });
                self.gpu.chunks.push((buffer, lines.len() as u32));
            }
            self.owner = Arc::downgrade(&mesh.lines);
        }
        let mut camera = [[0_f32; 4]; 7 + MAX_PLANES];
        camera[..4].copy_from_slice(&draw.matrix);
        camera[4] = mesh.size;
        camera[5] = mesh.ink;
        if draw.deformation {
            camera[6][0] = draw.edge_scale;
        }
        camera[7..].copy_from_slice(&draw.clips);
        queue.write_buffer(&self.gpu.uniform, 0, bytemuck::cast_slice(&camera));
    }

    pub(super) fn paint(&self, pass: &mut wgpu::RenderPass<'static>) {
        pass.set_pipeline(&self.gpu.pipeline);
        pass.set_bind_group(0, &self.gpu.bind, &[]);
        for (buffer, count) in &self.gpu.chunks {
            pass.set_vertex_buffer(0, buffer.slice(..));
            pass.draw(0..8, 0..*count);
        }
    }
}
