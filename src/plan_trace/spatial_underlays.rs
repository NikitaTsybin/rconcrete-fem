//! Raster/vector underlays on their storey plane, using the scene depth buffer.
use super::*;
use eframe::egui_wgpu::{self, wgpu};
use std::sync::Arc;
use wgpu::util::DeviceExt;
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Vertex {
    p: [f32; 3],
    uv: [f32; 2],
}
// Preserve exactly the preview's two depth triangles when replacing parts by tiles.
// Clamping world depths independently at tile corners would change occlusion after refinement.
fn patch_vertices(
    corners: [Pos2; 4],
    depths: [f32; 4],
    rect: Rect,
    bounds: [f32; 4],
    uv: [f32; 4],
) -> Vec<Vertex> {
    let [x0, y0, x1, y1] = bounds;
    let vertex = |[x, y]: [f32; 2]| {
        let p = corners[3] + (corners[2] - corners[3]) * x + (corners[0] - corners[3]) * y;
        let depth = if x + y >= 1. {
            depths[0] * (1. - x) + depths[1] * (x + y - 1.) + depths[2] * (1. - y)
        } else {
            depths[0] * y + depths[2] * x + depths[3] * (1. - x - y)
        };
        Vertex {
            p: [
                (p.x - rect.left()) / rect.width() * 2. - 1.,
                1. - (p.y - rect.top()) / rect.height() * 2.,
                depth,
            ],
            uv: [
                uv[0] + (uv[2] - uv[0]) * (x - x0) / (x1 - x0),
                uv[1] + (uv[3] - uv[1]) * (y - y0) / (y1 - y0),
            ],
        }
    };
    let mut out = vec![];
    for upper in [false, true] {
        let input = [[x0, y1], [x1, y1], [x1, y0], [x0, y0]];
        let mut polygon = vec![];
        for (a, b) in input
            .into_iter()
            .zip(input.into_iter().cycle().skip(1))
            .take(4)
        {
            let da = a[0] + a[1] - 1.;
            let db = b[0] + b[1] - 1.;
            let inside = |d: f32| if upper { d >= 0. } else { d <= 0. };
            if inside(da) {
                polygon.push(a);
            }
            if inside(da) != inside(db) {
                let t = da / (da - db);
                polygon.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
            }
        }
        for i in 1..polygon.len().saturating_sub(1) {
            for p in [polygon[0], polygon[i], polygon[i + 1]] {
                out.push(vertex(p));
            }
        }
    }
    out
}
fn page_depths(corners: [(Pos2, f64); 4], depth_points: &[(Pos2, f64)]) -> [f32; 4] {
    let near = depth_points
        .iter()
        .map(|p| p.1)
        .fold(f64::NEG_INFINITY, f64::max);
    let far = depth_points
        .iter()
        .map(|p| p.1)
        .fold(f64::INFINITY, f64::min);
    let span = (near - far).max(1.);
    // Preserve the plane. Per-corner saturation bends a page into two triangles.
    corners.map(|(_, d)| ((near - d) / span) as f32 * 0.98 + 0.01 - 0.000005)
}
struct Page {
    image: Arc<Vec<u8>>,
    bind: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    vertices: wgpu::Buffer,
}
struct Gpu {
    format: wgpu::TextureFormat,
    pipeline: Option<wgpu::RenderPipeline>,
    pages: BTreeMap<u64, Page>,
}
struct Draw {
    clips: super::sections::ClipPlanes,
    live: Arc<Vec<u64>>,
    id: u64,
    image: Arc<Vec<u8>>,
    size: [u32; 2],
    vertices: Vec<Vertex>,
    opacity: f32,
}
const SHADER: &str = r#"
@group(0) @binding(0) var image:texture_2d<f32>;
@group(0) @binding(1) var filtering:sampler;
struct Params {alpha:vec4<f32>,planes:array<vec4<f32>,12>};
@group(0) @binding(2) var<uniform> params:Params;
struct Output { @builtin(position) p:vec4<f32>, @location(0) uv:vec2<f32>, @location(1) clip_position:vec4<f32> };
@vertex fn vs_main(@location(0) p:vec3<f32>,@location(1) uv:vec2<f32>)->Output {
 var o:Output;o.p=vec4<f32>(p,1.0);o.uv=uv;o.clip_position=o.p;return o;
}
fn clipped(p:vec4<f32>)->bool {
    for(var i=0u;i<12u;i++) {
        let plane=params.planes[i];
        if all(plane.xyz==vec3<f32>(0.0)) {break;}
        if dot(plane,p)<-0.000001 {return true;}
    }
    return false;
}
@fragment fn fs_gamma(v:Output)->@location(0) vec4<f32> {
 if clipped(v.clip_position) {discard;}
 let c=textureSample(image,filtering,v.uv);let a=c.a*params.alpha.x;
 if a<0.001 { discard; } return vec4<f32>(c.rgb*a,a);
}
@fragment fn fs_linear(v:Output)->@location(0) vec4<f32> {
 if clipped(v.clip_position) {discard;}
 let c=textureSample(image,filtering,v.uv);let a=c.a*params.alpha.x;
 if a<0.001 { discard; }
 let low=c.rgb/12.92;let high=pow((c.rgb+vec3<f32>(0.055))/1.055,vec3<f32>(2.4));
 return vec4<f32>(select(high,low,c.rgb<vec3<f32>(0.04045))*a,a);
}
"#;
#[cfg(test)]
pub(super) fn validate_shader(device: &wgpu::Device) {
    let _ = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("underlay clip shader test"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
}
pub(super) fn install(cc: &eframe::CreationContext<'_>) {
    super::pdf_vector_gpu::install(cc);
    if let Some(s) = &cc.wgpu_render_state {
        s.renderer.write().callback_resources.insert(Gpu {
            format: s.target_format,
            pipeline: None,
            pages: BTreeMap::new(),
        });
    }
}
// Cleanup also runs with no PDF draw calls, so hiding PDFs releases their GPU images.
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
impl Draw {
    fn uniform_values(&self) -> [[f32; 4]; 1 + super::sections::MAX_PLANES] {
        let mut values = [[0.; 4]; 1 + super::sections::MAX_PLANES];
        values[0][0] = self.opacity;
        values[1..].copy_from_slice(&self.clips);
        values
    }
}
impl egui_wgpu::CallbackTrait for Draw {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &egui_wgpu::ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut egui_wgpu::CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(gpu) = resources.get_mut::<Gpu>() else {
            return vec![];
        };
        gpu.pages.retain(|id, _| self.live.contains(id));
        let pipeline = gpu.pipeline.get_or_insert_with(|| {
            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("3D PDF"),
                source: wgpu::ShaderSource::Wgsl(SHADER.into()),
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("3D PDF depth"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: 20,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x2],
                    }],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(if gpu.format.is_srgb() {
                        "fs_linear"
                    } else {
                        "fs_gamma"
                    }),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: gpu.format,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth24Plus,
                    depth_write_enabled: false,
                    depth_compare: wgpu::CompareFunction::LessEqual,
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview: None,
                cache: None,
            })
        });
        if gpu
            .pages
            .get(&self.id)
            .is_none_or(|p| !Arc::ptr_eq(&p.image, &self.image))
        {
            // Keep GPU images only for pages used recently; independent page buffers avoid prepare/paint aliasing.
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("3D PDF image"),
                size: wgpu::Extent3d {
                    width: self.size[0],
                    height: self.size[1],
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
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &self.image,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(self.size[0] * 4),
                    rows_per_image: Some(self.size[1]),
                },
                wgpu::Extent3d {
                    width: self.size[0],
                    height: self.size[1],
                    depth_or_array_layers: 1,
                },
            );
            let view = texture.create_view(&Default::default());
            let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            });
            let uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("PDF opacity"),
                contents: bytemuck::cast_slice(&self.uniform_values()),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            });
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("3D PDF bind"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: uniform.as_entire_binding(),
                    },
                ],
            });
            let vertices = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("PDF quad"),
                size: 65536,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            gpu.pages.insert(
                self.id,
                Page {
                    image: self.image.clone(),
                    bind,
                    uniform,
                    vertices,
                },
            );
        }
        if let Some(page) = gpu.pages.get(&self.id) {
            queue.write_buffer(
                &page.uniform,
                0,
                bytemuck::cast_slice(&self.uniform_values()),
            );
            queue.write_buffer(&page.vertices, 0, bytemuck::cast_slice(&self.vertices));
        }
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
        if let (Some(pipeline), Some(page)) = (&gpu.pipeline, gpu.pages.get(&self.id)) {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &page.bind, &[]);
            pass.set_vertex_buffer(0, page.vertices.slice(..));
            pass.draw(0..self.vertices.len() as u32, 0..1);
        }
    }
}
impl App {
    pub(super) fn pdf_underlay_depth_points(
        &self,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
    ) -> Vec<(Pos2, f64)> {
        if !self.show_dxf {
            return Vec::new();
        }
        self.underlays
            .iter()
            .filter(|u| {
                matches!(u.data, crate::plan_trace::underlay::Data::Pdf { .. })
                    && u.visible
                    && u.transparency < 1.
                    && !self.underlay_hidden(u.id)
            })
            .flat_map(|u| {
                let z = if self.building.enabled {
                    let floor = self
                        .building
                        .underlay_floors
                        .get(&u.id)
                        .copied()
                        .unwrap_or(self.building.floors[0].id);
                    self.building.floor(floor).elevation_mm
                } else {
                    0.
                };
                u.corners()
                    .into_iter()
                    .flatten()
                    .map(move |p| project([p[0], p[1], z]))
            })
            .collect()
    }
    pub(super) fn spatial_underlays(
        &self,
        painter: &egui::Painter,
        rect: Rect,
        project: &impl Fn([f64; 3]) -> (Pos2, f64),
        projected: &[(Pos2, f64)],
        depth_points: &[(Pos2, f64)],
        scene: &crate::plan_trace::fem::shell::Scene,
    ) {
        if !self.show_dxf {
            cleanup(painter, rect, vec![]);
            super::pdf_vector_gpu::cleanup(painter, rect, vec![]);
            return;
        }
        let mut owners = self
            .underlays
            .iter()
            .filter(|u| {
                u.visible
                    && u.transparency < 1.
                    && !self.underlay_hidden(u.id)
                    && matches!(u.data, crate::plan_trace::underlay::Data::Pdf { .. })
            })
            .map(|u| u.id)
            .collect::<Vec<_>>();
        let base_owners = owners.clone();
        owners.retain(|id| {
            let u = self.underlays.iter().find(|u| u.id == *id).unwrap();
            if !matches!(
                u.data,
                crate::plan_trace::underlay::Data::Pdf {
                    source: Some(_),
                    ..
                }
            ) {
                return false;
            }
            let z = if self.building.enabled {
                self.building
                    .floor(
                        self.building
                            .underlay_floors
                            .get(id)
                            .copied()
                            .unwrap_or(self.building.floors[0].id),
                    )
                    .elevation_mm
            } else {
                0.
            };
            u.corners().is_some_and(|q| {
                Rect::from_points(&q.map(|p| project([p[0], p[1], z]).0)).intersects(rect)
            })
        });
        self.pdf_tiles.borrow_mut().retain(&owners);
        self.pdf_vectors.borrow_mut().begin(&owners);
        let mut native_vectors = BTreeMap::new();
        // Prepare refinement before collecting GPU lifetimes; completed tiles can evict older ones.
        let mut refined = BTreeMap::new();
        for u in self.underlays.iter().filter(|u| owners.contains(&u.id)) {
            let crate::plan_trace::underlay::Data::Pdf { size_mm, .. } = &u.data else {
                continue;
            };
            let z = if self.building.enabled {
                self.building
                    .floor(
                        self.building
                            .underlay_floors
                            .get(&u.id)
                            .copied()
                            .unwrap_or(self.building.floors[0].id),
                    )
                    .elevation_mm
            } else {
                0.
            };
            let corners = [[0., 0.], [size_mm[0], 0.], *size_mm, [0., size_mm[1]]].map(|p| {
                let q = u.point(p);
                project([q[0], q[1], z]).0
            });
            if Rect::from_points(&corners).intersects(rect) {
                let display = if self.vector_pdf {
                    self.pdf_vectors.borrow_mut().get(u, painter.ctx())
                } else {
                    super::super::pdf_vector_cache::Display::Raster
                };
                match display {
                    super::super::pdf_vector_cache::Display::Vector(mesh) => {
                        self.pdf_tiles.borrow_mut().remove_owner(u.id);
                        native_vectors.insert(u.id, mesh);
                    }
                    super::super::pdf_vector_cache::Display::Pending => {}
                    super::super::pdf_vector_cache::Display::Raster => {
                        refined.insert(
                            u.id,
                            self.pdf_tiles.borrow_mut().draw(
                                u,
                                corners,
                                rect,
                                painter.ctx(),
                                false,
                            ),
                        );
                    }
                }
            }
        }
        let mut live = base_owners
            .into_iter()
            .filter(|id| !native_vectors.contains_key(id))
            .collect::<Vec<_>>();
        live.extend(self.pdf_tiles.borrow().gpu_ids());
        live.extend(refined.values().flatten().map(|t| t.id));
        cleanup(painter, rect, live.clone());
        let live = Arc::new(live);
        self.spatial
            .pdf_sources
            .borrow_mut()
            .retain(|id, _| live.contains(id));
        let mut vectors = spatial_depth::Builder::new(rect, depth_points);
        let mut occlusion = None;
        for u in self
            .underlays
            .iter()
            .filter(|u| u.visible && u.transparency < 1. && !self.underlay_hidden(u.id))
        {
            let z = if self.building.enabled {
                let floor = self
                    .building
                    .underlay_floors
                    .get(&u.id)
                    .copied()
                    .unwrap_or(self.building.floors[0].id);
                self.building.floor(floor).elevation_mm
            } else {
                0.
            };
            let selected =
                self.underlay_selection.contains(&u.id) || self.selected_underlay == Some(u.id);
            let hover = self.spatial.underlay_hover == Some(u.id)
                && self.mode.is_none()
                && self.clipboard_op.is_none()
                && self.scaling_op.is_none();
            if self.underlay_selectable(u) && (selected || hover) {
                if let Some(q) = self.underlay_corners(u.id) {
                    let q = q.map(|p| project([p[0], p[1], z]));
                    for i in 0..4 {
                        vectors.line_on_face(
                            [q[i], q[(i + 1) % 4]],
                            1.5,
                            if selected {
                                Color32::YELLOW
                            } else {
                                Color32::LIGHT_BLUE
                            },
                            [q[0], q[1], q[2]],
                        );
                    }
                }
            }
            match &u.data {
                crate::plan_trace::underlay::Data::Pdf {
                    width,
                    height,
                    rgba,
                    size_mm,
                    ..
                } => {
                    let corners =
                        [[0., 0.], [size_mm[0], 0.], *size_mm, [0., size_mm[1]]].map(|p| {
                            let q = u.point(p);
                            project([q[0], q[1], z])
                        });
                    if !Rect::from_points(&corners.map(|p| p.0)).intersects(rect) {
                        continue;
                    }
                    let depths = page_depths(corners, depth_points);
                    if let Some(mesh) = native_vectors.remove(&u.id) {
                        super::pdf_vector_gpu::paint(
                            painter,
                            rect,
                            u.id,
                            mesh,
                            corners.map(|p| p.0),
                            depths,
                            1. - u.transparency,
                            false,
                        );
                        continue;
                    }
                    let mut sources = self.spatial.pdf_sources.borrow_mut();
                    let token = rgba.as_ptr() as usize;
                    let cached = sources
                        .entry(u.id)
                        .or_insert_with(|| (token, Arc::new(rgba.clone())));
                    if cached.0 != token {
                        *cached = (token, Arc::new(rgba.clone()));
                    }
                    let image = cached.1.clone();
                    let tiles = refined.remove(&u.id).unwrap_or_default();
                    let vertices =
                        |bounds, uv| patch_vertices(corners.map(|p| p.0), depths, rect, bounds, uv);
                    let base_vertices = super::super::pdf_tiles::base_regions(&tiles)
                        .into_iter()
                        .flat_map(|b| vertices(b, b))
                        .collect::<Vec<_>>();
                    if !base_vertices.is_empty() {
                        painter.add(egui_wgpu::Callback::new_paint_callback(
                            rect,
                            Draw {
                                clips: spatial_depth::clips(),
                                live: live.clone(),
                                id: u.id,
                                image,
                                size: [*width, *height],
                                vertices: base_vertices,
                                opacity: 1. - u.transparency,
                            },
                        ));
                    }
                    for tile in tiles {
                        painter.add(egui_wgpu::Callback::new_paint_callback(
                            rect,
                            Draw {
                                clips: spatial_depth::clips(),
                                live: live.clone(),
                                id: tile.id,
                                image: tile.image,
                                size: [crate::plan_trace::pdf_import::TILE; 2],
                                vertices: vertices(
                                    tile.bounds,
                                    [0., 0., tile.uv_max[0], tile.uv_max[1]],
                                ),
                                opacity: 1. - u.transparency,
                            },
                        ));
                    }
                }
                crate::plan_trace::underlay::Data::Dxf(_) => {
                    let Some(d) = u.drawing() else { continue };
                    let ink = |layer: &str, rgb: [u8; 3]| {
                        let style = self.layers.get(layer);
                        if style.is_some_and(|s| !s.visible) {
                            None
                        } else {
                            Some(
                                style
                                    .map_or(Color32::from_rgb(rgb[0], rgb[1], rgb[2]), |s| {
                                        s.ink(rgb)
                                    })
                                    .gamma_multiply(1. - u.transparency),
                            )
                        }
                    };
                    for path in &d.paths {
                        let Some(color) = ink(&path.layer, path.color.rgb()) else {
                            continue;
                        };
                        let width = self.layers.get(&path.layer).map_or(1., |s| s.width);
                        for (a, b) in path
                            .points
                            .iter()
                            .zip(path.points.iter().cycle().skip(1))
                            .take(if path.closed {
                                path.points.len()
                            } else {
                                path.points.len().saturating_sub(1)
                            })
                        {
                            vectors.line(
                                [project([a[0], a[1], z]), project([b[0], b[1], z])],
                                width,
                                color,
                            );
                        }
                    }
                    for (triangles, rgb, layer) in &d.fills {
                        if let Some(color) = ink(layer, rgb.rgb()) {
                            for t in triangles {
                                vectors.triangle(
                                    t.map(|p| project([p[0], p[1], z])),
                                    color,
                                    0.000005,
                                );
                            }
                        }
                    }
                    if self.show_text {
                        let occ = occlusion.get_or_insert_with(|| {
                            spatial_results::Occlusion::new_visible(rect, scene, projected, self)
                        });
                        for label in &d.labels {
                            let Some(color) = ink(&label.layer, label.color.rgb()) else {
                                continue;
                            };
                            let p = project([label.point[0], label.point[1], z]);
                            if !occ.visible(p.0, p.1) {
                                continue;
                            }
                            let a = label.angle;
                            let end = project([
                                label.point[0] + a.cos() * label.height,
                                label.point[1] + a.sin() * label.height,
                                z,
                            ])
                            .0;
                            let size = (end - p.0).length().clamp(1., 200.);
                            let galley = painter.layout_no_wrap(
                                label.text.clone(),
                                egui::FontId::proportional(size),
                                color,
                            );
                            let mut text = egui::epaint::TextShape::new(p.0, galley, color);
                            text.angle = (end - p.0).angle();
                            painter.add(text);
                        }
                    }
                }
            }
        }
        super::pdf_vector_gpu::cleanup(painter, rect, self.pdf_vectors.borrow().drawn.clone());
        spatial_depth::paint_layer(
            painter,
            rect,
            Arc::new(vectors.vertices),
            spatial_depth::Layer::Underlay,
        );
    }
}

#[cfg(test)]
mod pdf_depth_tests {
    use super::*;
    #[test]
    fn large_rotated_pdf_keeps_its_plane_and_only_hides_the_wall_below_it() {
        use crate::plan_trace::underlay::{Data, Underlay};
        let mut app = App::new_project();
        app.spatial.enabled = true;
        app.underlays.push(Underlay {
            id: 1,
            name: "large.pdf".into(),
            visible: true,
            transparency: 0.,
            origin: [-1000., -1000.],
            scale: 1.,
            scale_y: Some(1.7),
            angle_rad: 0.36,
            data: Data::Pdf {
                width: 1,
                height: 1,
                rgba: vec![255; 4],
                size_mm: [20000., 20000.],
                page: 1,
                source: None,
            },
        });
        let project = |[x, y, z]: [f64; 3]| {
            (
                egui::pos2((100. + x * 0.02) as f32, (500. + (y - z) * 0.02) as f32),
                y + z,
            )
        };
        let mut shared = vec![
            project([2000., 2000., -1000.]),
            project([2000., 2000., 1000.]),
        ];
        let pdf_points = app.pdf_underlay_depth_points(&project);
        assert_eq!(pdf_points.len(), 4);
        shared.extend(pdf_points);
        let corners = app.underlays[0]
            .corners()
            .unwrap()
            .map(|p| project([p[0], p[1], 0.]));
        let depths = page_depths(corners, &shared);
        assert!(
            (depths[0] + depths[2] - depths[1] - depths[3]).abs() < 1e-6,
            "a flat page must stay planar"
        );
        let near = shared.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max);
        let far = shared.iter().map(|p| p.1).fold(f64::INFINITY, f64::min);
        for z in [-1000., 1000.] {
            let local = app.underlays[0].transform().inverse([2000., 2000. - z]);
            let [t, s] = local.map(|v| v / 20000.);
            let pdf =
                depths[0] + (depths[1] - depths[0]) * t as f32 + (depths[3] - depths[0]) * s as f32;
            let wall = ((near - project([2000., 2000., z]).1) / (near - far)) as f32 * 0.98 + 0.01;
            assert_eq!(wall < pdf, z > 0., "incorrect occlusion at Z={z}");
        }
        app.underlays[0].visible = false;
        assert!(app.pdf_underlay_depth_points(&project).is_empty());
        app.underlays[0].visible = true;
        app.underlays[0].transparency = 1.;
        assert!(app.pdf_underlay_depth_points(&project).is_empty());
    }
    #[test]
    fn pdf_refinement_keeps_the_previews_depth_and_total_coverage() {
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(100., 100.));
        let corners = [
            rect.left_bottom(),
            rect.right_bottom(),
            rect.right_top(),
            rect.left_top(),
        ];
        let depths = [0.03, 0.9, 1., 0.2]; // Nonplanar after clipping to the scene depth interval.
        let whole = patch_vertices(corners, depths, rect, [0., 0., 1., 1.], [0., 0., 1., 1.]);
        for v in &whole {
            assert!(v.p[2].is_finite());
        }
        let mut area = 0.;
        for bounds in [
            [0., 0., 0.4, 0.7],
            [0.4, 0., 1., 0.7],
            [0., 0.7, 0.4, 1.],
            [0.4, 0.7, 1., 1.],
        ] {
            let patch = patch_vertices(corners, depths, rect, bounds, bounds);
            for triangle in patch.chunks_exact(3) {
                let a = triangle[0].p;
                let b = triangle[1].p;
                let c = triangle[2].p;
                area += ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() / 2.;
                for v in triangle {
                    let x = (v.p[0] + 1.) / 2.;
                    let y = (1. - v.p[1]) / 2.;
                    let expected = if x + y >= 1. {
                        depths[0] * (1. - x) + depths[1] * (x + y - 1.) + depths[2] * (1. - y)
                    } else {
                        depths[0] * y + depths[2] * x + depths[3] * (1. - x - y)
                    };
                    assert!((v.p[2] - expected).abs() < 1e-6);
                    assert!((v.uv[0] - x).abs() < 1e-6 && (v.uv[1] - y).abs() < 1e-6);
                }
            }
        }
        assert!((area - 4.).abs() < 1e-5);
    }
}
