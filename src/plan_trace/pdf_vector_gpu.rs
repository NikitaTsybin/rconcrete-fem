//! Retained PDF triangles -> bounded viewport surface -> one opacity/depth composite.
//! The viewport surface is overwritten on camera changes, never cached by zoom.
use super::*;
use crate::plan_trace::pdf_vector::{Mesh, Vertex as SourceVertex};
use eframe::egui_wgpu::{self, wgpu};
use std::sync::Arc;
use wgpu::util::DeviceExt;
const MAX_PIXELS: f64 = 1_572_864.; // <=6 MiB per resolve surface, at most two; shared MSAA <=24 MiB.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Quad {
    p: [f32; 3],
    uv: [f32; 2],
}
struct Page {
    owner: Arc<Mesh>,
    vertex: wgpu::Buffer,
    index: wgpu::Buffer,
    camera: wgpu::Buffer,
    camera_bind: wgpu::BindGroup,
    image_binds: Vec<wgpu::BindGroup>,
    quad: wgpu::Buffer,
    params: wgpu::Buffer,
    bind: wgpu::BindGroup,
    target: wgpu::TextureView,
    size: [u32; 2],
    signature: [f32; 12],
}
struct Scratch {
    size: [u32; 2],
    view: wgpu::TextureView,
}
struct Gpu {
    srgb: bool,
    samples: u32,
    source: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    pages: BTreeMap<u64, Page>,
    scratch: Option<Scratch>,
}
struct Draw {
    id: u64,
    mesh: Arc<Mesh>,
    corners: [Pos2; 4],
    depths: [f32; 4],
    rect: Rect,
    opacity: f32,
    flat: bool,
    clips: super::sections::ClipPlanes,
}
const SOURCE: &str = r#"
struct Camera {origin:vec4<f32>,x:vec4<f32>,y:vec4<f32>,viewport:vec4<f32>};
@group(0) @binding(0) var<uniform> camera:Camera;
@group(1) @binding(0) var picture:texture_2d<f32>;
@group(1) @binding(1) var picture_sampler:sampler;
struct Out {@builtin(position) p:vec4<f32>,@location(0) color:vec4<f32>,@location(1) uv:vec2<f32>,@location(2) @interpolate(flat) image:u32};
@vertex fn vs_main(@location(0) p:vec2<f32>,@location(1) color:vec4<f32>,@location(2) anchor:vec2<f32>)->Out {
 var position=camera.origin.xy+camera.x.xy*p.x+camera.y.xy*p.y;
 let center=camera.origin.xy+camera.x.xy*anchor.x+camera.y.xy*anchor.y;
 let delta=(position-center)*camera.viewport.xy*0.5;let distance=length(delta);
 if color.a>0. && distance>0.000001 && distance<0.5 {position=center+delta/distance/camera.viewport.xy;}
 var o:Out;o.p=vec4<f32>(position,0.,1.);o.color=color;o.uv=anchor;o.image=select(0u,1u,color.a==0.);return o;
}
@fragment fn fs_main(v:Out)->@location(0) vec4<f32> {
 let sampled=textureSample(picture,picture_sampler,v.uv);
 let color=select(v.color,sampled,v.image==1u);return vec4<f32>(color.rgb*color.a,color.a);
}
"#;
const COMPOSITE: &str = r#"
@group(0) @binding(0) var image:texture_2d<f32>;
@group(0) @binding(1) var filtering:sampler;
struct Params {options:vec4<f32>,planes:array<vec4<f32>,14>};
@group(0) @binding(2) var<uniform> params:Params;
struct Out {@builtin(position) p:vec4<f32>,@location(0) uv:vec2<f32>,@location(1) clip_position:vec4<f32>};
@vertex fn vs_main(@location(0) p:vec3<f32>,@location(1) uv:vec2<f32>)->Out {
 var o:Out;o.p=vec4<f32>(p.xy,select(p.z,0.,params.options.z>0.5),1.);o.uv=uv;o.clip_position=o.p;return o;
}
@fragment fn fs_main(v:Out)->@location(0) vec4<f32> {
 for(var i=0u;i<14u;i++){let plane=params.planes[i];if all(plane.xyz==vec3<f32>(0.)){break;}if dot(plane,v.clip_position)<-0.000001 {discard;}}
 let c=textureSample(image,filtering,v.uv);let alpha=c.a*params.options.x;if alpha<0.001 {discard;}
 let rgb=c.rgb/max(c.a,0.000001);let low=rgb/12.92;let high=pow((rgb+vec3<f32>(0.055))/1.055,vec3<f32>(2.4));
 let linear=select(high,low,rgb<vec3<f32>(0.04045));return vec4<f32>(select(rgb,linear,params.options.y>0.5)*alpha,alpha);
}
"#;
#[cfg(not(all(target_arch = "wasm32", feature = "parallel-solver")))]
pub(super) fn install(cc: &eframe::CreationContext<'_>) {
    let Some(s) = &cc.wgpu_render_state else {
        return;
    };
    let device = &s.device;
    let samples = if s
        .adapter
        .get_texture_format_features(wgpu::TextureFormat::Rgba8Unorm)
        .flags
        .contains(wgpu::TextureFormatFeatureFlags::MULTISAMPLE_X4)
    {
        4
    } else {
        1
    };
    let source_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("PDF vector source"),
        source: wgpu::ShaderSource::Wgsl(SOURCE.into()),
    });
    let final_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("PDF vector opacity"),
        source: wgpu::ShaderSource::Wgsl(COMPOSITE.into()),
    });
    let source = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("PDF vector retained mesh"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &source_shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<SourceVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0=>Float32x2,1=>Unorm8x4,2=>Float32x2],
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: &source_shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        },
        multiview_mask: None,
        cache: None,
    });
    let composite = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("PDF vector composite"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &final_shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: 20,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x2],
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module: &final_shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: s.target_format,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth24Plus,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    });
    s.renderer.write().callback_resources.insert(Gpu {
        srgb: s.target_format.is_srgb(),
        samples,
        source,
        composite,
        pages: BTreeMap::new(),
        scratch: None,
    });
}
fn texture(device: &wgpu::Device, size: [u32; 2], samples: u32) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("PDF vector current viewport"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | if samples == 1 {
                    wgpu::TextureUsages::TEXTURE_BINDING
                } else {
                    wgpu::TextureUsages::empty()
                },
            view_formats: &[],
        })
        .create_view(&Default::default())
}
fn surface_size(rect: Rect, ppp: f32, limit: u32) -> [u32; 2] {
    let w = (rect.width() * ppp).max(1.) as f64;
    let h = (rect.height() * ppp).max(1.) as f64;
    let scale = (MAX_PIXELS / (w * h))
        .sqrt()
        .min(limit as f64 / w)
        .min(limit as f64 / h)
        .min(1.);
    [
        (w * scale).floor().max(1.) as u32,
        (h * scale).floor().max(1.) as u32,
    ]
}
impl Draw {
    fn camera(&self) -> [f32; 12] {
        let ndc = |p: Pos2| {
            egui::vec2(
                (p.x - self.rect.left()) / self.rect.width() * 2. - 1.,
                1. - (p.y - self.rect.top()) / self.rect.height() * 2.,
            )
        };
        let origin = ndc(self.corners[3]);
        let x = ndc(self.corners[2]) - origin;
        let y = ndc(self.corners[0]) - origin;
        [
            origin.x, origin.y, 0., 0., x.x, x.y, 0., 0., y.x, y.y, 0., 0.,
        ]
    }
    fn quad(&self) -> [Quad; 6] {
        let uv = self.corners.map(|p| {
            [
                (p.x - self.rect.left()) / self.rect.width(),
                (p.y - self.rect.top()) / self.rect.height(),
            ]
        });
        [0, 1, 2, 0, 2, 3].map(|i| Quad {
            p: [uv[i][0] * 2. - 1., 1. - uv[i][1] * 2., self.depths[i]],
            uv: uv[i],
        })
    }
}
impl egui_wgpu::CallbackTrait for Draw {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &egui_wgpu::ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(gpu) = resources.get_mut::<Gpu>() else {
            return vec![];
        };
        let size = surface_size(
            self.rect,
            screen.pixels_per_point,
            device.limits().max_texture_dimension_2d,
        );
        let camera = self.camera();
        let mut page = gpu.pages.remove(&self.id);
        if page
            .as_ref()
            .is_none_or(|p| !Arc::ptr_eq(&p.owner, &self.mesh) || p.size != size)
        {
            let vertex = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("PDF vector vertices"),
                contents: bytemuck::cast_slice(&self.mesh.vertices),
                usage: wgpu::BufferUsages::VERTEX,
            });
            let index = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("PDF vector indices"),
                contents: bytemuck::cast_slice(&self.mesh.indices),
                usage: wgpu::BufferUsages::INDEX,
            });
            let camera_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("PDF vector camera"),
                size: 64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let camera_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &gpu.source.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera_buffer.as_entire_binding(),
                }],
            });
            let mut image_binds = vec![];
            for image in std::iter::once(None).chain(self.mesh.images.iter().map(Some)) {
                let (width, height, rgba) = image.map_or((1, 1, &[255u8; 4][..]), |i| {
                    (i.width, i.height, i.rgba.as_slice())
                });
                let tex = device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("PDF embedded image"),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                });
                queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &tex,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    rgba,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(width * 4),
                        rows_per_image: Some(height),
                    },
                    wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                );
                let view = tex.create_view(&Default::default());
                let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
                    mag_filter: wgpu::FilterMode::Linear,
                    min_filter: wgpu::FilterMode::Linear,
                    ..Default::default()
                });
                image_binds.push(device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &gpu.source.get_bind_group_layout(1),
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&sampler),
                        },
                    ],
                }));
            }
            let target = texture(device, size, 1);
            let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            });
            let params = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("PDF vector opacity and clips"),
                size: (16 + super::sections::MAX_PLANES * 16) as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &gpu.composite.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&target),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: params.as_entire_binding(),
                    },
                ],
            });
            let quad = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("PDF vector page depth"),
                size: 120,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            page = Some(Page {
                owner: self.mesh.clone(),
                vertex,
                index,
                camera: camera_buffer,
                camera_bind,
                image_binds,
                quad,
                params,
                bind,
                target,
                size,
                signature: [f32::NAN; 12],
            });
        }
        let mut page = page.unwrap();
        if page.signature != camera {
            let mut values = camera.to_vec();
            values.extend([size[0] as f32, size[1] as f32, 0., 0.]);
            queue.write_buffer(&page.camera, 0, bytemuck::cast_slice(&values));
            if gpu.samples > 1 && gpu.scratch.as_ref().is_none_or(|s| s.size != size) {
                gpu.scratch = Some(Scratch {
                    size,
                    view: texture(device, size, gpu.samples),
                });
            }
            let (target, resolve) = if gpu.samples > 1 {
                (&gpu.scratch.as_ref().unwrap().view, Some(&page.target))
            } else {
                (&page.target, None)
            };
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    multiview_mask: None,
                    label: Some("PDF vector view"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        depth_slice: None,
                        view: target,
                        resolve_target: resolve,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_pipeline(&gpu.source);
                pass.set_bind_group(0, &page.camera_bind, &[]);
                pass.set_vertex_buffer(0, page.vertex.slice(..));
                pass.set_index_buffer(page.index.slice(..), wgpu::IndexFormat::Uint32);
                for run in &self.mesh.runs {
                    pass.set_bind_group(1, &page.image_binds[run.image.map_or(0, |i| i + 1)], &[]);
                    pass.draw_indexed(run.start..run.start + run.count, 0, 0..1);
                }
            }
            page.signature = camera;
        }
        let mut params = [[0.; 4]; 1 + super::sections::MAX_PLANES];
        params[0] = [
            self.opacity,
            if gpu.srgb { 1. } else { 0. },
            if self.flat { 1. } else { 0. },
            0.,
        ];
        params[1..].copy_from_slice(&super::sections::depth_biased_clips(self.clips, 0.000005));
        queue.write_buffer(&page.params, 0, bytemuck::cast_slice(&params));
        queue.write_buffer(&page.quad, 0, bytemuck::cast_slice(&self.quad()));
        gpu.pages.insert(self.id, page);
        vec![]
    }
    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &egui_wgpu::CallbackResources,
    ) {
        let Some(gpu) = resources.get::<Gpu>() else {
            return;
        };
        let Some(page) = gpu.pages.get(&self.id) else {
            return;
        };
        pass.set_pipeline(&gpu.composite);
        pass.set_bind_group(0, &page.bind, &[]);
        pass.set_vertex_buffer(0, page.quad.slice(..));
        pass.draw(0..6, 0..1);
    }
}
struct Cleanup(Vec<u64>);
impl egui_wgpu::CallbackTrait for Cleanup {
    fn prepare(
        &self,
        _: &wgpu::Device,
        _: &wgpu::Queue,
        _: &egui_wgpu::ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        if let Some(gpu) = resources.get_mut::<Gpu>() {
            gpu.pages.retain(|id, _| self.0.contains(id));
            if gpu.pages.is_empty() {
                gpu.scratch = None;
            }
        }
        vec![]
    }
    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        _: &mut wgpu::RenderPass<'static>,
        _: &egui_wgpu::CallbackResources,
    ) {
    }
}
pub(super) fn cleanup(painter: &egui::Painter, rect: Rect, live: Vec<u64>) {
    painter.add(egui_wgpu::Callback::new_paint_callback(rect, Cleanup(live)));
}
pub(super) fn paint(
    painter: &egui::Painter,
    rect: Rect,
    id: u64,
    mesh: Arc<Mesh>,
    corners: [Pos2; 4],
    depths: [f32; 4],
    opacity: f32,
    flat: bool,
) {
    painter.add(egui_wgpu::Callback::new_paint_callback(
        rect,
        Draw {
            id,
            mesh,
            corners,
            depths,
            rect,
            opacity,
            flat,
            clips: if flat {
                super::sections::NO_CLIPS
            } else {
                super::spatial_depth::clips()
            },
        },
    ));
}
#[cfg(test)]
pub(super) fn validate_shader(device: &wgpu::Device) {
    for source in [SOURCE, COMPOSITE] {
        let _ = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("PDF vector shader validation"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
    }
}
