//! One-time PDF interpretation into page-local indexed triangles. No camera inputs.
//! Unsupported compositing is rejected atomically: the existing raster renderer remains authoritative.
use hayro::hayro_interpret::{
    self as pdf, BlendMode, ClipPath, Device, FillRule, GlyphDrawMode, Paint, PathDrawMode,
    SoftMask,
};
use kurbo::{Affine, BezPath, PathEl, Rect, Shape};
use lyon_tessellation::{
    math::point, path::Path, BuffersBuilder, FillOptions, FillTessellator, FillVertex,
    VertexBuffers,
};
use pdf::font::Glyph;
#[path = "pdf_snap_lines.rs"]
mod snap_lines;
const VECTOR_CACHE_MIB: usize = 128;
pub const PAGE_BYTES: usize = VECTOR_CACHE_MIB * 1024 * 1024;
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    pub point: [f32; 2],
    pub color: [u8; 4],
    pub anchor: [f32; 2],
}
#[derive(Debug)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}
#[derive(Debug)]
pub struct Run {
    pub start: u32,
    pub count: u32,
    pub image: Option<usize>,
}
#[derive(Default, Debug)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub images: Vec<Image>,
    pub runs: Vec<Run>,
    pub(crate) snap_lines: snap_lines::Lines,
}
impl Mesh {
    pub fn bytes(&self) -> usize {
        self.render_bytes() + self.snap_lines.bytes()
    }
    fn render_bytes(&self) -> usize {
        self.vertices.len() * 20
            + self.indices.len() * 4
            + self.images.iter().map(|i| i.rgba.len()).sum::<usize>()
            + self.runs.len() * 12
    }
    fn compact(&mut self) {
        let mut map = std::collections::HashMap::<[i64; 5], u32>::new();
        let mut vertices = Vec::new();
        for index in &mut self.indices {
            let vertex = self.vertices[*index as usize];
            let q = |v: f32| (v as f64 * 16777216.).round() as i64;
            let key = [
                q(vertex.point[0]),
                q(vertex.point[1]),
                q(vertex.anchor[0]),
                q(vertex.anchor[1]),
                u32::from_le_bytes(vertex.color) as i64,
            ];
            *index = *map.entry(key).or_insert_with(|| {
                let id = vertices.len() as u32;
                vertices.push(vertex);
                id
            });
        }
        self.vertices = vertices;
    }
    pub fn encode(&self) -> Vec<u8> {
        let mut b = b"PDFVEC04".to_vec();
        for n in [
            self.vertices.len(),
            self.indices.len(),
            self.runs.len(),
            self.images.len(),
        ] {
            b.extend((n as u32).to_le_bytes());
        }
        b.extend(bytemuck::cast_slice(&self.vertices));
        b.extend(bytemuck::cast_slice(&self.indices));
        for r in &self.runs {
            for n in [r.start, r.count, r.image.map_or(u32::MAX, |i| i as u32)] {
                b.extend(n.to_le_bytes());
            }
        }
        for i in &self.images {
            for n in [i.width, i.height, i.rgba.len() as u32] {
                b.extend(n.to_le_bytes());
            }
            b.extend(&i.rgba);
        }
        self.snap_lines.encode(&mut b);
        b
    }
    pub fn decode(b: &[u8]) -> Result<Self, String> {
        let bad = || "PDF: неверная смешанная геометрия".to_string();
        if b.len() < 28 || b.len() > PAGE_BYTES + 4096 || &b[..8] != b"PDFVEC04" {
            return Err(bad());
        }
        let u = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize;
        let (n, m, r, k) = (u(8), u(12), u(16), u(20));
        if n < 4
            || m < 6
            || m % 3 != 0
            || n > PAGE_BYTES / 20
            || m > PAGE_BYTES / 4
            || r > PAGE_BYTES / 12
            || k > 256
        {
            return Err(bad());
        }
        let end = 24 + n * 20 + m * 4 + r * 12;
        if end > b.len() {
            return Err(bad());
        }
        let vertices = b[24..24 + n * 20]
            .chunks_exact(20)
            .map(|p| Vertex {
                point: [
                    f32::from_le_bytes(p[..4].try_into().unwrap()),
                    f32::from_le_bytes(p[4..8].try_into().unwrap()),
                ],
                color: p[8..12].try_into().unwrap(),
                anchor: [
                    f32::from_le_bytes(p[12..16].try_into().unwrap()),
                    f32::from_le_bytes(p[16..20].try_into().unwrap()),
                ],
            })
            .collect::<Vec<_>>();
        let indices = b[24 + n * 20..24 + n * 20 + m * 4]
            .chunks_exact(4)
            .map(|p| u32::from_le_bytes(p.try_into().unwrap()))
            .collect::<Vec<_>>();
        if vertices.iter().any(|v| {
            v.point
                .iter()
                .any(|x| !x.is_finite() || *x < -0.001 || *x > 1.001)
                || v.anchor.iter().any(|x| !x.is_finite() || x.abs() > 1e6)
        }) || indices.iter().any(|&i| i as usize >= n)
        {
            return Err(bad());
        }
        let runs = (0..r)
            .map(|i| {
                let at = 24 + n * 20 + m * 4 + i * 12;
                let image = u(at + 8);
                Run {
                    start: u(at) as u32,
                    count: u(at + 4) as u32,
                    image: if image == u32::MAX as usize {
                        None
                    } else {
                        Some(image)
                    },
                }
            })
            .collect::<Vec<_>>();
        let mut cursor = 0;
        for run in &runs {
            if run.start as usize != cursor
                || run.count % 3 != 0
                || run.count as usize > m - cursor
                || run.image.is_some_and(|i| i >= k)
            {
                return Err(bad());
            }
            cursor += run.count as usize;
        }
        if cursor != m {
            return Err(bad());
        }
        let mut at = end;
        let mut images = vec![];
        for _ in 0..k {
            if at + 12 > b.len() {
                return Err(bad());
            }
            let (width, height, len) = (u(at), u(at + 4), u(at + 8));
            at += 12;
            if width == 0
                || height == 0
                || width > 4096
                || height > 4096
                || width * height > PAGE_BYTES / 4
                || len != width * height * 4
                || at + len > b.len()
            {
                return Err(bad());
            }
            images.push(Image {
                width: width as u32,
                height: height as u32,
                rgba: b[at..at + len].to_vec(),
            });
            at += len;
        }
        let mesh = Self {
            vertices,
            indices,
            runs,
            images,
            snap_lines: snap_lines::Lines::decode(&b[at..]).ok_or_else(bad)?,
        };
        if mesh.bytes() > PAGE_BYTES {
            return Err(bad());
        }
        Ok(mesh)
    }
}
pub fn extract(bytes: Vec<u8>, number: u32) -> Result<Mesh, String> {
    use pdf::util::TransformExt;
    let doc = super::pdf_import::parse(bytes)?;
    let page = doc
        .pages()
        .get(number.checked_sub(1).ok_or("PDF: номер страницы")? as usize)
        .ok_or("PDF: страница не найдена")?;
    let (w, h) = page.render_dimensions();
    if !w.is_finite() || !h.is_finite() || w <= 0. || h <= 0. {
        return Err("PDF: размер страницы".into());
    }
    let norm = Affine::scale_non_uniform(1. / w as f64, 1. / h as f64);
    let cache = pdf::InterpreterCache::new();
    let mut context = pdf::Context::new(
        page.initial_transform(true).to_kurbo(),
        Rect::new(0., 0., w as f64, h as f64),
        &cache,
        page.xref(),
        pdf::InterpreterSettings::default(),
    );
    let mut device = Collector {
        mesh: Mesh {
            vertices: vec![
                Vertex {
                    point: [0., 0.],
                    anchor: [0., 0.],
                    color: [255; 4],
                },
                Vertex {
                    point: [1., 0.],
                    anchor: [1., 0.],
                    color: [255; 4],
                },
                Vertex {
                    point: [1., 1.],
                    anchor: [1., 1.],
                    color: [255; 4],
                },
                Vertex {
                    point: [0., 1.],
                    anchor: [0., 1.],
                    color: [255; 4],
                },
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            runs: vec![Run {
                start: 0,
                count: 6,
                image: None,
            }],
            images: vec![],
            snap_lines: Default::default(),
        },
        norm,
        clips: vec![Clip {
            rect: Rect::new(0., 0., 1., 1.),
            complex: vec![],
        }],
        failure: None,
        depth: 0,
        tess: FillTessellator::new(),
        current_image: None,
    };
    pdf::interpret_page(page, &mut context, &mut device);
    if device.mesh.vertices.iter().any(|v| {
        v.point
            .iter()
            .chain(&v.anchor)
            .any(|x| !x.is_finite() || x.abs() > 1e6)
    }) {
        return Err("PDF: неверные координаты".into());
    }
    if let Some(error) = device.failure {
        Err(error)
    } else {
        device.mesh.compact();
        device.mesh.vertices.shrink_to_fit();
        device.mesh.indices.shrink_to_fit();
        let remaining = PAGE_BYTES.saturating_sub(device.mesh.render_bytes());
        device.mesh.snap_lines.finish(remaining);
        Ok(device.mesh)
    }
}
#[derive(Clone)]
struct ClipTriangle {
    points: [[f32; 2]; 3],
}
impl rstar::RTreeObject for ClipTriangle {
    type Envelope = rstar::AABB<[f32; 2]>;
    fn envelope(&self) -> Self::Envelope {
        rstar::AABB::from_corners(
            [0, 1].map(|i| {
                self.points
                    .iter()
                    .map(|p| p[i])
                    .fold(f32::INFINITY, f32::min)
            }),
            [0, 1].map(|i| {
                self.points
                    .iter()
                    .map(|p| p[i])
                    .fold(f32::NEG_INFINITY, f32::max)
            }),
        )
    }
}
#[derive(Clone)]
struct Clip {
    rect: Rect,
    complex: Vec<std::sync::Arc<rstar::RTree<ClipTriangle>>>,
}
fn triangle_area(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f64 {
    (b[0] as f64 - a[0] as f64) * (c[1] as f64 - a[1] as f64)
        - (b[1] as f64 - a[1] as f64) * (c[0] as f64 - a[0] as f64)
}
fn cut_polygon(input: Vec<Vertex>, a: [f32; 2], b: [f32; 2], sign: f32) -> Vec<Vertex> {
    let mut out = vec![];
    let distance =
        |p: [f32; 2]| sign * ((b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]));
    for i in 0..input.len() {
        let (p, q) = (input[i], input[(i + 1) % input.len()]);
        let (d, e) = (distance(p.point), distance(q.point));
        if d >= 0. {
            out.push(p);
        }
        if (d >= 0.) != (e >= 0.) {
            let t = d / (d - e);
            out.push(Vertex {
                point: [
                    p.point[0] + (q.point[0] - p.point[0]) * t,
                    p.point[1] + (q.point[1] - p.point[1]) * t,
                ],
                anchor: [
                    p.anchor[0] + (q.anchor[0] - p.anchor[0]) * t,
                    p.anchor[1] + (q.anchor[1] - p.anchor[1]) * t,
                ],
                color: p.color,
            });
        }
    }
    out
}
struct Collector {
    mesh: Mesh,
    norm: Affine,
    clips: Vec<Clip>,
    failure: Option<String>,
    depth: usize,
    tess: FillTessellator,
    current_image: Option<usize>,
}
impl Collector {
    fn reserve_mesh(&mut self, additional: usize) -> bool {
        if self.mesh.render_bytes() + additional > PAGE_BYTES {
            self.mesh.compact();
        }
        if self.mesh.render_bytes() + additional > PAGE_BYTES {
            #[cfg(test)]
            eprintln!(
                "PDF limit: bytes={} vertices={} triangles={} images={}",
                self.mesh.bytes(),
                self.mesh.vertices.len(),
                self.mesh.indices.len() / 3,
                self.mesh.images.len()
            );
            self.reject(&format!(
                "PDF: геометрия страницы превышает лимит векторного кэша ({VECTOR_CACHE_MIB} МиБ)"
            ));
            false
        } else {
            true
        }
    }
    fn reject(&mut self, why: &str) {
        if self.failure.is_none() {
            self.failure = Some(why.into());
            self.mesh = Mesh::default();
        }
    }
    fn fill(&mut self, path: &BezPath, transform: Affine, color: [u8; 4], rule: FillRule) {
        if self.failure.is_some() || color[3] == 0 {
            return;
        }
        if path.elements().len() > 20000 {
            self.reject("PDF: слишком сложный путь");
            return;
        }
        let path = self.norm * transform * path.clone();
        let mut builder = Path::builder();
        let mut open = false;
        for e in path.elements() {
            let p = |p: kurbo::Point| point(p.x as f32, p.y as f32);
            match *e {
                PathEl::MoveTo(a) => {
                    if open {
                        builder.end(false);
                    }
                    builder.begin(p(a));
                    open = true;
                }
                PathEl::LineTo(a) if open => {
                    builder.line_to(p(a));
                }
                PathEl::QuadTo(a, b) if open => {
                    builder.quadratic_bezier_to(p(a), p(b));
                }
                PathEl::CurveTo(a, b, c) if open => {
                    builder.cubic_bezier_to(p(a), p(b), p(c));
                }
                PathEl::ClosePath if open => {
                    builder.end(true);
                    open = false;
                }
                _ => {}
            }
        }
        if open {
            builder.end(false);
        }
        let path = builder.build();
        let mut buffers: VertexBuffers<[f32; 2], u16> = VertexBuffers::new();
        let options = FillOptions::default()
            .with_tolerance(0.000001)
            .with_fill_rule(match rule {
                FillRule::NonZero => lyon_tessellation::FillRule::NonZero,
                FillRule::EvenOdd => lyon_tessellation::FillRule::EvenOdd,
            });
        if self
            .tess
            .tessellate_path(
                &path,
                &options,
                &mut BuffersBuilder::new(&mut buffers, |v: FillVertex| v.position().to_array()),
            )
            .is_err()
        {
            self.reject("PDF: путь не удалось триангулировать");
            return;
        }
        self.append(VertexBuffers {
            vertices: buffers
                .vertices
                .into_iter()
                .map(|p| Vertex {
                    point: p,
                    anchor: p,
                    color,
                })
                .collect(),
            indices: buffers.indices,
        });
    }

    fn stroke(
        &mut self,
        path: &BezPath,
        transform: Affine,
        color: [u8; 4],
        props: &pdf::StrokeProps,
    ) {
        use lyon_tessellation::{
            LineCap, LineJoin, StrokeOptions, StrokeTessellator, StrokeVertex,
        };
        if path.elements().len() > 20000 {
            self.reject("PDF: слишком сложная линия");
            return;
        }
        let dashed;
        let path = if props.dash_array.is_empty() {
            path
        } else {
            let dash = props
                .dash_array
                .iter()
                .map(|&x| x as f64)
                .collect::<Vec<_>>();
            if dash.iter().any(|x| !x.is_finite() || *x < 0.) || dash.iter().all(|x| *x == 0.) {
                self.reject("PDF: некорректный штрих");
                return;
            }
            dashed = kurbo::dash(
                path.elements().iter().copied(),
                props.dash_offset as f64,
                &dash,
            )
            .take(20001)
            .collect::<BezPath>();
            if dashed.elements().len() > 20000 {
                self.reject("PDF: слишком много штрихов");
                return;
            }
            &dashed
        };
        // CAD sheets can contain tens of thousands of individually capped lines.
        // Only the caps need flattening on a straight segment. Keep the original
        // tolerance for curves, joins and tiny strokes that lyon might merge.
        let width = props.line_width.max(0.01);
        let cap_tolerance = (width * 0.01).clamp(0.001, 0.015);
        let tolerance = match path.elements() {
            [PathEl::MoveTo(a), PathEl::LineTo(b)]
                if matches!(props.line_cap, kurbo::Cap::Round)
                    && a.distance(*b) >= f64::from(cap_tolerance) =>
            {
                cap_tolerance
            }
            _ => 0.001,
        };
        let mut builder = Path::builder();
        let mut open = false;
        let p = |p: kurbo::Point| point(p.x as f32, p.y as f32);
        for e in path.elements() {
            match *e {
                PathEl::MoveTo(a) => {
                    if open {
                        builder.end(false);
                    }
                    builder.begin(p(a));
                    open = true;
                }
                PathEl::LineTo(a) if open => {
                    builder.line_to(p(a));
                }
                PathEl::QuadTo(a, b) if open => {
                    builder.quadratic_bezier_to(p(a), p(b));
                }
                PathEl::CurveTo(a, b, c) if open => {
                    builder.cubic_bezier_to(p(a), p(b), p(c));
                }
                PathEl::ClosePath if open => {
                    builder.end(true);
                    open = false;
                }
                _ => {}
            }
        }
        if open {
            builder.end(false);
        }
        let path = builder.build();
        let cap = match props.line_cap {
            kurbo::Cap::Butt => LineCap::Butt,
            kurbo::Cap::Square => LineCap::Square,
            kurbo::Cap::Round => LineCap::Round,
        };
        let join = match props.line_join {
            kurbo::Join::Round => LineJoin::Round,
            kurbo::Join::Bevel => LineJoin::Bevel,
            _ => LineJoin::Miter,
        };
        let options = StrokeOptions::default()
            .with_line_width(width)
            .with_line_cap(cap)
            .with_line_join(join)
            .with_miter_limit(props.miter_limit.max(1.))
            .with_tolerance(tolerance);
        let matrix = self.norm * transform;
        let xy = |p: lyon_tessellation::math::Point| {
            let q = matrix * kurbo::Point::new(p.x as f64, p.y as f64);
            [q.x as f32, q.y as f32]
        };
        let mut buffers: VertexBuffers<Vertex, u16> = VertexBuffers::new();
        if StrokeTessellator::new()
            .tessellate_path(
                &path,
                &options,
                &mut BuffersBuilder::new(&mut buffers, |v: StrokeVertex| Vertex {
                    point: xy(v.position()),
                    anchor: xy(v.position_on_path()),
                    color,
                }),
            )
            .is_err()
        {
            self.reject("PDF: линия не триангулирована");
            return;
        }
        self.append(buffers);
    }
    fn append(&mut self, mut buffers: VertexBuffers<Vertex, u16>) {
        let indices = buffers
            .indices
            .chunks_exact(3)
            .filter(|t| {
                triangle_area(
                    buffers.vertices[t[0] as usize].point,
                    buffers.vertices[t[1] as usize].point,
                    buffers.vertices[t[2] as usize].point,
                )
                .abs()
                    > 1e-18
            })
            .flatten()
            .copied()
            .collect();
        buffers.indices = indices;
        let start = self.mesh.indices.len();
        let current_clip = self.clips.last().unwrap().clone();
        let clip = current_clip.rect;
        let inside =
            |p: Vertex| clip.contains(kurbo::Point::new(p.point[0] as f64, p.point[1] as f64));
        if current_clip.complex.is_empty() && buffers.vertices.iter().all(|&p| inside(p)) {
            if !self.reserve_mesh(buffers.vertices.len() * 20 + buffers.indices.len() * 4) {
                return;
            }
            let offset = self.mesh.vertices.len() as u32;
            self.mesh.vertices.extend(buffers.vertices.into_iter());
            self.mesh
                .indices
                .extend(buffers.indices.into_iter().map(|i| i as u32 + offset));
        } else {
            for triangle in buffers.indices.chunks_exact(3) {
                let mut poly = triangle
                    .iter()
                    .map(|&i| buffers.vertices[i as usize])
                    .collect::<Vec<_>>();
                for (axis, limit, lower) in [
                    (0, clip.x0 as f32, true),
                    (0, clip.x1 as f32, false),
                    (1, clip.y0 as f32, true),
                    (1, clip.y1 as f32, false),
                ] {
                    let mut clipped = vec![];
                    for i in 0..poly.len() {
                        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
                        let test = |p: Vertex| {
                            if lower {
                                p.point[axis] >= limit
                            } else {
                                p.point[axis] <= limit
                            }
                        };
                        if test(a) {
                            clipped.push(a);
                        }
                        if test(a) != test(b) {
                            let t = (limit - a.point[axis]) / (b.point[axis] - a.point[axis]);
                            clipped.push(Vertex {
                                point: [
                                    a.point[0] + (b.point[0] - a.point[0]) * t,
                                    a.point[1] + (b.point[1] - a.point[1]) * t,
                                ],
                                anchor: [
                                    a.anchor[0] + (b.anchor[0] - a.anchor[0]) * t,
                                    a.anchor[1] + (b.anchor[1] - a.anchor[1]) * t,
                                ],
                                color: a.color,
                            });
                        }
                    }
                    poly = clipped;
                }
                let mut polygons = vec![poly];
                for tree in &current_clip.complex {
                    let mut next = vec![];
                    for poly in polygons {
                        if poly.len() < 3 {
                            continue;
                        }
                        let bounds = rstar::AABB::from_corners(
                            [0, 1].map(|i| {
                                poly.iter()
                                    .map(|v| v.point[i])
                                    .fold(f32::INFINITY, f32::min)
                            }),
                            [0, 1].map(|i| {
                                poly.iter()
                                    .map(|v| v.point[i])
                                    .fold(f32::NEG_INFINITY, f32::max)
                            }),
                        );
                        for triangle in tree.locate_in_envelope_intersecting(&bounds) {
                            let [a, b, c] = triangle.points;
                            let area =
                                (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
                            if area.abs() < 1e-15 {
                                continue;
                            }
                            let mut clipped = poly.clone();
                            for (p, q) in [(a, b), (b, c), (c, a)] {
                                clipped = cut_polygon(clipped, p, q, area.signum());
                            }
                            if clipped.len() >= 3 {
                                next.push(clipped);
                            }
                            if next.len() > 65536 {
                                self.reject("PDF: слишком сложное пересечение обрезок");
                                return;
                            }
                        }
                    }
                    polygons = next;
                }
                for poly in polygons {
                    if poly.len() < 3
                        || (1..poly.len() - 1).all(|i| {
                            triangle_area(poly[0].point, poly[i].point, poly[i + 1].point).abs()
                                <= 1e-18
                        })
                    {
                        continue;
                    }
                    if !self.reserve_mesh(poly.len() * 20 + (poly.len() - 2) * 12) {
                        return;
                    }
                    let base = self.mesh.vertices.len() as u32;
                    self.mesh.vertices.extend(poly.iter().copied());
                    for i in 1..poly.len() - 1 {
                        if triangle_area(poly[0].point, poly[i].point, poly[i + 1].point).abs()
                            <= 1e-18
                        {
                            continue;
                        }
                        self.mesh
                            .indices
                            .extend([base, base + i as u32, base + i as u32 + 1]);
                    }
                }
            }
        }
        let count = self.mesh.indices.len() - start;
        if count > 0 {
            if let Some(last) =
                self.mesh.runs.last_mut().filter(|r| {
                    r.image == self.current_image && (r.start + r.count) as usize == start
                })
            {
                last.count += count as u32;
            } else {
                self.mesh.runs.push(Run {
                    start: start as u32,
                    count: count as u32,
                    image: self.current_image,
                });
            }
        }
    }
}
impl<'a> Device<'a> for Collector {
    fn draw_path(
        &mut self,
        path: &BezPath,
        transform: Affine,
        paint: &Paint<'a>,
        mode: &PathDrawMode,
    ) {
        if self.failure.is_some() {
            return;
        }
        let Paint::Color(color) = paint else {
            self.reject("PDF: узор или градиент");
            return;
        };
        let color = color.to_rgba().to_rgba8();
        if color[3] == 0 {
            return;
        }
        if self.depth == 0 && path.elements().len() <= 20000 {
            self.mesh
                .snap_lines
                .collect(path, self.norm * transform, self.clips.last().unwrap());
        }
        match mode {
            PathDrawMode::Fill(rule) => self.fill(path, transform, color, *rule),
            PathDrawMode::Stroke(props) => self.stroke(path, transform, color, props),
        }
    }
    fn draw_glyph(
        &mut self,
        glyph: &Glyph<'a>,
        transform: Affine,
        glyph_transform: Affine,
        paint: &Paint<'a>,
        mode: &GlyphDrawMode,
    ) {
        if self.failure.is_some() || matches!(mode, GlyphDrawMode::Invisible) {
            return;
        }
        match glyph {
            Glyph::Outline(g) => {
                self.depth += 1;
                match mode {
                    GlyphDrawMode::Fill => self.draw_path(
                        &g.outline(),
                        transform * glyph_transform,
                        paint,
                        &PathDrawMode::Fill(FillRule::NonZero),
                    ),
                    GlyphDrawMode::Stroke(s) => self.draw_path(
                        &(glyph_transform * g.outline()),
                        transform,
                        paint,
                        &PathDrawMode::Stroke(s.clone()),
                    ),
                    _ => {}
                }
                self.depth -= 1;
            }
            Glyph::Type3(g) => {
                if self.depth >= 8 {
                    self.reject("PDF: вложенность шрифта");
                    return;
                }
                self.depth += 1;
                g.interpret(self, transform, glyph_transform, paint);
                self.depth -= 1;
            }
        }
    }
    fn push_clip_path(&mut self, clip: &ClipPath) {
        if self.failure.is_some() {
            return;
        }
        if self.clips.len() > 64 || clip.path.elements().len() > 20000 {
            self.reject("PDF: слишком сложная обрезка");
            return;
        }
        let normalized = self.norm * clip.path.clone();
        let bounds = normalized.bounding_box();
        let mut current = self.clips.last().unwrap().clone();
        current.rect = current.rect.intersect(bounds);
        let rectangular = normalized.elements().len() <= 6
            && normalized.elements().iter().all(|e| match e {
                PathEl::MoveTo(p) | PathEl::LineTo(p) => {
                    ((p.x - bounds.x0).abs() < 1e-8 || (p.x - bounds.x1).abs() < 1e-8)
                        && ((p.y - bounds.y0).abs() < 1e-8 || (p.y - bounds.y1).abs() < 1e-8)
                }
                PathEl::ClosePath => true,
                _ => false,
            })
            && normalized.segments().all(|e| match e {
                kurbo::PathSeg::Line(l) => {
                    (l.p0.x - l.p1.x).abs() < 1e-8 || (l.p0.y - l.p1.y).abs() < 1e-8
                }
                _ => false,
            });
        if !rectangular {
            let mut temporary = Collector {
                mesh: Mesh::default(),
                norm: self.norm,
                clips: vec![Clip {
                    rect: Rect::new(0., 0., 1., 1.),
                    complex: vec![],
                }],
                failure: None,
                depth: 0,
                tess: FillTessellator::new(),
                current_image: None,
            };
            temporary.fill(&clip.path, Affine::IDENTITY, [255; 4], clip.fill);
            if temporary.failure.is_some() || temporary.mesh.indices.len() > 150000 {
                self.reject("PDF: слишком сложная обрезка");
                return;
            }
            let triangles = temporary
                .mesh
                .indices
                .chunks_exact(3)
                .map(|t| ClipTriangle {
                    points: [
                        temporary.mesh.vertices[t[0] as usize].point,
                        temporary.mesh.vertices[t[1] as usize].point,
                        temporary.mesh.vertices[t[2] as usize].point,
                    ],
                })
                .collect();
            current
                .complex
                .push(std::sync::Arc::new(rstar::RTree::bulk_load(triangles)));
        }
        self.clips.push(current);
    }
    fn pop_clip_path(&mut self) {
        if self.clips.len() > 1 {
            self.clips.pop();
        }
    }
    fn set_soft_mask(&mut self, mask: Option<SoftMask<'a>>) {
        if mask.is_some() {
            self.reject("PDF: мягкая маска");
        }
    }
    fn set_blend_mode(&mut self, mode: BlendMode) {
        if mode != BlendMode::Normal {
            self.reject("PDF: режим смешивания");
        }
    }
    fn push_transparency_group(
        &mut self,
        opacity: f32,
        mask: Option<SoftMask<'a>>,
        mode: BlendMode,
    ) {
        if opacity != 1. || mask.is_some() || mode != BlendMode::Normal {
            self.reject("PDF: группа прозрачности");
        }
    }
    fn pop_transparency_group(&mut self) {}
    fn draw_image(&mut self, image: pdf::Image<'a, '_>, transform: Affine) {
        if self.failure.is_some() {
            return;
        }
        if image.width() as u64 * image.height() as u64 * 4 > PAGE_BYTES as u64
            || self.mesh.images.len() >= 256
        {
            self.reject("PDF: слишком большое изображение");
            return;
        }
        let pdf::Image::Raster(raster) = image else {
            self.reject("PDF: трафаретное изображение");
            return;
        };
        let mut decoded = None;
        raster.with_rgba(
            |data, alpha| {
                let (width, height) = (data.width(), data.height());
                let (sx, sy) = data.scale_factors();
                if alpha
                    .as_ref()
                    .is_some_and(|a| a.width != width || a.height != height)
                {
                    return;
                }
                let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
                for i in 0..width as usize * height as usize {
                    let rgb = match &data {
                        pdf::ImageData::Rgb(d) => {
                            [d.data[i * 3], d.data[i * 3 + 1], d.data[i * 3 + 2]]
                        }
                        pdf::ImageData::Luma(d) => [d.data[i]; 3],
                    };
                    rgba.extend(rgb);
                    rgba.push(alpha.as_ref().map_or(255, |a| a.data[i]));
                }
                decoded = Some((
                    Image {
                        width,
                        height,
                        rgba,
                    },
                    sx,
                    sy,
                ));
            },
            None,
        );
        let Some((image, sx, sy)) = decoded else {
            self.reject("PDF: изображение не декодировано");
            return;
        };
        if !self.reserve_mesh(image.rgba.len() + 200) {
            return;
        }
        let matrix = self.norm * transform * Affine::scale_non_uniform(sx as f64, sy as f64);
        let vertices = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]]
            .map(|uv| {
                let p = matrix
                    * kurbo::Point::new(
                        uv[0] as f64 * image.width as f64,
                        uv[1] as f64 * image.height as f64,
                    );
                Vertex {
                    point: [p.x as f32, p.y as f32],
                    anchor: uv,
                    color: [0; 4],
                }
            })
            .to_vec();
        self.current_image = Some(self.mesh.images.len());
        self.mesh.images.push(image);
        self.append(VertexBuffers {
            vertices,
            indices: vec![0, 1, 2, 0, 2, 3],
        });
        self.current_image = None;
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    pub fn document(
        content: &str,
        page_options: &str,
        resources: &str,
        extra: Vec<String>,
    ) -> Vec<u8> {
        let mut objects=vec!["<< /Type /Catalog /Pages 2 0 R >>".to_string(),"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] {page_options} /Resources << /Font << /F1 5 0 R >> {resources} >> /Contents 4 0 R >>"),
            format!("<< /Length {} >>\nstream\n{content}\nendstream",content.len()),"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into()];
        objects.extend(extra);
        let mut bytes = b"%PDF-1.4\n".to_vec();
        let mut offsets = vec![0];
        for (i, o) in objects.iter().enumerate() {
            offsets.push(bytes.len());
            bytes.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
        }
        let xref = bytes.len();
        bytes.extend(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len()).bytes());
        for n in &offsets[1..] {
            bytes.extend(format!("{n:010} 00000 n \n").bytes());
        }
        bytes.extend(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF",
                offsets.len()
            )
            .bytes(),
        );
        bytes
    }
    fn sample(mesh: &Mesh, p: [f32; 2]) -> [u8; 3] {
        let mut color = [255.; 3];
        for t in mesh.indices.chunks_exact(3) {
            let a = mesh.vertices[t[0] as usize];
            let b = mesh.vertices[t[1] as usize];
            let c = mesh.vertices[t[2] as usize];
            let cross = |a: [f32; 2], b: [f32; 2], p: [f32; 2]| {
                (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
            };
            let d = [
                cross(a.point, b.point, p),
                cross(b.point, c.point, p),
                cross(c.point, a.point, p),
            ];
            if d.iter().all(|x| *x >= 0.) || d.iter().all(|x| *x <= 0.) {
                if cross(a.point, b.point, c.point).abs() < 1e-14 {
                    continue;
                }
                let alpha = a.color[3] as f32 / 255.;
                for i in 0..3 {
                    color[i] = a.color[i] as f32 * alpha + color[i] * (1. - alpha);
                }
            }
        }
        color.map(|c| c.round() as u8)
    }

    #[test]
    #[ignore = "requires the supplied local plan PDF"]
    fn supplied_plan_is_hybrid_vector_and_preserves_images() {
        let path = std::env::var("MINI_FEM_PDF_PLAN").expect("set MINI_FEM_PDF_PLAN");
        let mesh = extract(std::fs::read(path).unwrap(), 1).unwrap();
        eprintln!(
            "mesh bytes={} vertices={} triangles={} images={} runs={}",
            mesh.bytes(),
            mesh.vertices.len(),
            mesh.indices.len() / 3,
            mesh.images.len(),
            mesh.runs.len()
        );
        assert!(mesh.vertices.len() > 1000);
        assert_eq!(mesh.images.len(), 1);
        assert!(mesh.runs.iter().any(|r| r.image.is_some()));
        let decoded = Mesh::decode(&mesh.encode()).unwrap();
        assert_eq!(decoded.images[0].rgba, mesh.images[0].rgba);
        assert!(mesh.bytes() <= PAGE_BYTES);
    }
    #[test]
    fn pdf_vector_fill_rules_clips_and_rotation_match_raster_reference() {
        for (content, options) in [
            (
                "1 0 0 rg 10 10 180 80 re f 0 0 0 rg 20 20 100 60 re 40 40 20 20 re f*",
                "",
            ),
            ("q 50 20 40 40 re W n 1 0 0 rg 0 0 200 100 re f Q", ""),
            (
                "1 0 0 rg 20 10 80 60 re f",
                "/Rotate 90 /CropBox [10 5 190 95]",
            ),
        ] {
            let bytes = document(content, options, "", vec![]);
            let mesh = extract(bytes.clone(), 1).unwrap();
            let reference = super::super::pdf_import::decode_page(bytes, 0).unwrap();
            for x in [0.07, 0.17, 0.31, 0.43, 0.59, 0.77, 0.93] {
                for y in [0.13, 0.29, 0.47, 0.67, 0.89] {
                    let ix = (x * reference.width as f32).floor() as usize;
                    let iy = (y * reference.height as f32).floor() as usize;
                    let p = [
                        (ix as f32 + 0.5) / reference.width as f32,
                        (iy as f32 + 0.5) / reference.height as f32,
                    ];
                    let actual = sample(&mesh, p);
                    let expected = &reference.rgba[(iy * reference.width as usize + ix) * 4..][..3];
                    assert!(
                        actual
                            .iter()
                            .zip(expected)
                            .all(|(a, b)| (*a as i32 - *b as i32).abs() < 5),
                        "{p:?}: {actual:?} != {expected:?}"
                    );
                }
            }
            assert_eq!(Mesh::decode(&mesh.encode()).unwrap().indices, mesh.indices);
        }
    }
    #[test]
    fn pdf_vector_text_uses_font_outlines_and_keeps_letter_holes() {
        let bytes = document("0 0 0 rg BT /F1 60 Tf 20 20 Td (O) Tj ET", "", "", vec![]);
        let mesh = extract(bytes.clone(), 1).unwrap();
        let reference = super::super::pdf_import::decode_page(bytes, 0).unwrap();
        let mut dark = 0;
        let mut white = 0;
        for x in (20..70).step_by(3) {
            for y in (22..67).step_by(3) {
                let p = [(x as f32 + 0.19) / 200., 1. - (y as f32 + 0.37) / 100.];
                let ix = (p[0] * reference.width as f32) as usize;
                let iy = (p[1] * reference.height as f32) as usize;
                let value = reference.rgba[(iy * reference.width as usize + ix) * 4];
                if value > 250 {
                    white += 1;
                    assert!(sample(&mesh, p)[0] > 240);
                } else if value < 5 {
                    dark += 1;
                    assert!(sample(&mesh, p)[0] < 15);
                }
            }
        }
        assert!(dark > 10 && white > 10);
    }
    #[test]
    fn pdf_snap_clips_original_dashed_line_without_text_or_triangle_edges() {
        let doc = document(
            "q 40 10 120 60 re W n [4 3] 0 d 0 25 m 200 25 l S Q BT /F1 12 Tf 10 70 Td (ABC) Tj ET",
            "",
            "",
            vec![],
        );
        let mesh = Mesh::decode(&extract(doc, 1).unwrap().encode()).unwrap();
        let mut edges = vec![];
        mesh.snap_lines
            .visit([200., 100.], [100., 25.], 300., |e| edges.push(e));
        assert_eq!(edges.len(), 1);
        let [a, b] = edges[0];
        assert!((a[0] - 40.).abs() < 1e-4 && (b[0] - 160.).abs() < 1e-4);
        assert!((a[1] - 25.).abs() < 1e-4 && (b[1] - 25.).abs() < 1e-4);
    }
    #[test]
    fn pdf_snap_merges_visible_intervals_across_clip_triangles() {
        let doc = document(
            "q 0 0 m 200 0 l 160 100 l 40 100 l h W n 0 50 m 200 50 l S Q",
            "",
            "",
            vec![],
        );
        let mesh = extract(doc, 1).unwrap();
        let mut edges = vec![];
        mesh.snap_lines
            .visit([200., 100.], [100., 50.], 1., |e| edges.push(e));
        assert_eq!(edges.len(), 1);
        let [a, b] = edges[0];
        assert!((a[0] - 20.).abs() < 1e-4 && (b[0] - 180.).abs() < 1e-4);
    }
    #[test]
    fn pdf_vector_cad_lines_keep_round_caps_within_geometry_budget() {
        let mut content = String::from("0 0 0 RG 1 w 1 J\n");
        for y in (2..100).step_by(2) {
            content.push_str(&format!("10 {y} m 190 {y} l S\n"));
        }
        let mesh = extract(document(&content, "", "", vec![]), 1).unwrap();
        // Leave room for text and fills on sheets with 30,000 separate strokes.
        assert!(mesh.bytes() < 49 * 640);
        assert!(mesh.images.is_empty());
        for x in [9.6, 190.4] {
            assert_eq!(sample(&mesh, [x / 200., 0.5]), [0; 3]);
            assert_eq!(sample(&mesh, [x / 200., 0.504]), [255; 3]);
        }
        assert_eq!(sample(&mesh, [0.5, 0.5049]), [0; 3]);
        assert_eq!(sample(&mesh, [0.5, 0.5051]), [255; 3]);
    }
    #[test]
    fn pdf_vector_strokes_keep_width_anchors_dashes_and_caps() {
        let bytes = document(
            "0 0 0 RG 0.1 w 1 J [5 3] 0 d 10 50 m 190 50 l S",
            "",
            "",
            vec![],
        );
        let mesh = extract(bytes, 1).unwrap();
        assert!(mesh.vertices.iter().any(|v| v.point != v.anchor));
        assert!(mesh.indices.len() > 30);
        assert!(mesh.bytes() <= PAGE_BYTES);
        Mesh::decode(&mesh.encode()).unwrap();
    }
    #[test]
    fn pdf_vector_unsupported_pages_fall_back_atomically() {
        let blend = document(
            "/GS gs 0 0 100 100 re f",
            "",
            "/ExtGState << /GS << /BM /Multiply >> >>",
            vec![],
        );
        assert!(extract(blend, 1).is_err());
        assert!(Mesh::decode(b"PDFVEC04").is_err());
        let clip = document(
            "q 0 0 m 100 0 l 50 80 l h W n 1 0 0 rg 0 0 200 100 re f Q",
            "",
            "",
            vec![],
        );
        let mesh = extract(clip, 1).unwrap();
        assert_eq!(sample(&mesh, [0.25, 0.6]), [255, 0, 0]);
        assert_eq!(sample(&mesh, [0.8, 0.8]), [255; 3]);
        let image=document("q 100 0 0 100 0 0 cm /Im0 Do Q","","/XObject << /Im0 6 0 R >>",vec!["<< /Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Length 3 >>\nstream\n\0\0\0\nendstream".into()]);
        let mesh = extract(image, 1).unwrap();
        assert_eq!(mesh.images.len(), 1);
        assert_eq!(mesh.images[0].rgba, [0, 0, 0, 255]);
        Mesh::decode(&mesh.encode()).unwrap();
    }

    #[test]
    fn pdf_vector_supplied_quality_fixture_prepares_only_a_bounded_mesh() {
        let content = (0..200)
            .map(|i| format!("{} 0 m {} 100 l S ", i, i))
            .collect::<String>()
            + "BT /F1 8 Tf 20 50 Td (PDF vector) Tj ET";
        let mesh = extract(document(&content, "", "", vec![]), 1).unwrap();
        assert!(mesh.vertices.len() > 800);
        assert!(mesh.bytes() < PAGE_BYTES);
    }
}
