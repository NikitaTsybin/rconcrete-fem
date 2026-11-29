//! Bounded, view-driven PDF refinement, shared by 2D and 3D.
//! No rasterization on the UI thread and no image per continuous zoom value.
#[cfg(not(target_arch = "wasm32"))]
use super::pdf_import::TileDocument;
use super::{
    pdf_import::TILE,
    underlay::{Data, Underlay},
};
use eframe::egui::{self, Pos2, Rect};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{mpsc, Arc},
    time::Duration,
};
use web_time::Instant;
const CAPACITY: usize = 8; // 8 MiB RGBA; GPU copies are separately bounded to these eight tiles.
const SETTLE: Duration = Duration::from_millis(250);
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    owner: u64,
    token: usize,
    page: u32,
    level: u8,
    x: u32,
    y: u32,
}
struct Tile {
    image: Arc<Vec<u8>>,
    texture: Option<egui::TextureHandle>,
    serial: u64,
    used: u64,
}
struct View {
    signature: Vec<i64>,
    changed: Instant,
    _source: Arc<Vec<u8>>,
    wanted: Vec<Key>,
}
struct Pending {
    key: Key,
    rx: mpsc::Receiver<Result<Vec<u8>, String>>,
}
#[derive(Default)]
pub struct Cache {
    tiles: BTreeMap<Key, Tile>,
    views: BTreeMap<u64, View>,
    pending: Option<Pending>,
    failed: BTreeSet<(u64, usize)>,
    clock: u64,
    serial: u64,
    live: Vec<u64>,
    #[cfg(target_arch = "wasm32")]
    worker: Option<browser::Worker>,
}
pub struct DrawTile {
    pub id: u64,
    pub image: Arc<Vec<u8>>,
    pub texture: Option<egui::TextureId>,
    /// Image coordinates, top-left origin, normalized to the PDF page.
    pub bounds: [f32; 4],
    pub uv_max: [f32; 2],
}
pub fn quad(page: [Pos2; 4], bounds: [f32; 4]) -> [Pos2; 4] {
    let [x0, y0, x1, y1] = bounds;
    let at = |x, y| page[3] + (page[2] - page[3]) * x + (page[0] - page[3]) * y;
    [at(x0, y1), at(x1, y1), at(x1, y0), at(x0, y0)]
}
/// Remove refined areas from the preview: translucent PDFs must be blended only once.
pub fn base_regions(tiles: &[DrawTile]) -> Vec<[f32; 4]> {
    let mut regions: Vec<[f32; 4]> = vec![[0., 0., 1., 1.]];
    for tile in tiles {
        let [a, b, c, d] = tile.bounds;
        regions = regions
            .into_iter()
            .flat_map(|[x, y, z, w]| {
                let (l, t, r, bottom) = (x.max(a), y.max(b), z.min(c), w.min(d));
                if l >= r || t >= bottom {
                    return vec![[x, y, z, w]];
                }
                [
                    [x, y, z, t],
                    [x, bottom, z, w],
                    [x, t, l, bottom],
                    [r, t, z, bottom],
                ]
                .into_iter()
                .filter(|q| q[0] < q[2] && q[1] < q[3])
                .collect()
            })
            .collect();
    }
    regions
}
impl Cache {
    pub fn remove_owner(&mut self, id: u64) {
        self.tiles.retain(|k, _| k.owner != id);
        self.views.remove(&id);
        #[cfg(target_arch = "wasm32")]
        if self.pending.as_ref().is_some_and(|p| p.key.owner == id) {
            self.pending = None;
            self.worker = None;
        }
    }

    pub fn maintenance(&mut self, ctx: &egui::Context, visible: bool) {
        self.poll();
        if !visible {
            self.retain(&[]);
        }
        #[cfg(target_arch = "wasm32")]
        {
            if self.pending.is_none()
                && self
                    .worker
                    .as_ref()
                    .is_some_and(|w| w.idle() > Duration::from_secs(3))
            {
                self.worker = None;
            }
            if self.worker.is_some() {
                ctx.request_repaint_after(Duration::from_secs(3));
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        let _ = ctx;
    }

    pub fn retain(&mut self, live: &[u64]) {
        self.live = live.iter().take(CAPACITY).copied().collect();
        let live = &self.live;
        self.tiles.retain(|k, _| live.contains(&k.owner));
        self.views.retain(|k, _| live.contains(k));
        self.failed.retain(|(id, _)| live.contains(id));
        // Do not start another native rasterizer while an obsolete one is finishing.
        #[cfg(target_arch = "wasm32")]
        if self
            .pending
            .as_ref()
            .is_some_and(|p| !live.contains(&p.key.owner))
        {
            self.pending = None;
            self.worker = None;
        }
    }
    pub fn gpu_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.tiles.values().map(|t| t.serial)
    }
    pub fn draw(
        &mut self,
        u: &Underlay,
        corners: [Pos2; 4],
        rect: Rect,
        ctx: &egui::Context,
        flat: bool,
    ) -> Vec<DrawTile> {
        self.poll();
        if !flat {
            for tile in self.tiles.values_mut() {
                tile.texture = None;
            }
        }
        if !self.live.contains(&u.id) {
            return vec![];
        }
        let Data::Pdf {
            source: Some(source),
            size_mm,
            page,
            ..
        } = &u.data
        else {
            return vec![];
        };
        let token = Arc::as_ptr(source) as usize;
        self.tiles
            .retain(|k, _| k.owner != u.id || (k.token == token && k.page == *page));
        let signature = corners
            .iter()
            .flat_map(|p| [(p.x * 2.).round() as i64, (p.y * 2.).round() as i64])
            .chain([
                rect.left() as i64,
                rect.top() as i64,
                rect.right() as i64,
                rect.bottom() as i64,
                (ctx.pixels_per_point() * 100.).round() as i64,
                token as i64,
                *page as i64,
            ])
            .collect::<Vec<_>>();
        let now = Instant::now();
        let view = self.views.entry(u.id).or_insert_with(|| View {
            signature: signature.clone(),
            changed: now,
            _source: source.clone(),
            wanted: vec![],
        });
        if view.signature != signature {
            view._source = source.clone();
            view.signature = signature;
            view.changed = now;
            #[cfg(target_arch = "wasm32")]
            if self.pending.as_ref().is_some_and(|p| p.key.owner == u.id) {
                // terminate aborts WASM execution, rather than queuing more obsolete tiles.
                self.pending = None;
                self.worker = None;
            }
        }
        view.wanted = visible_tiles(
            u.id,
            token,
            *page,
            *size_mm,
            corners,
            rect,
            ctx.pixels_per_point(),
            CAPACITY / self.live.len().max(1),
        );
        let ready = now.duration_since(view.changed) >= SETTLE;
        let wanted = view.wanted.clone();
        if !ready {
            ctx.request_repaint_after(SETTLE.saturating_sub(now.duration_since(view.changed)));
        }
        #[cfg(target_arch = "wasm32")]
        if self.pending.is_none()
            && self
                .worker
                .as_ref()
                .is_some_and(|w| w.idle() > Duration::from_secs(3))
        {
            self.worker = None;
        }
        if ready && self.pending.is_none() && !self.failed.contains(&(u.id, token)) {
            if let Some(key) = wanted.iter().find(|k| !self.tiles.contains_key(k)).copied() {
                let rx = self.start(key, source.clone(), ctx.clone());
                self.pending = Some(Pending { key, rx });
            }
        }
        if self.pending.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
        // Release the dedicated browser WASM heap after inactivity, including invisible documents.
        #[cfg(target_arch = "wasm32")]
        if self.worker.is_some() {
            ctx.request_repaint_after(Duration::from_secs(3));
        }
        let dims = page_pixels(*size_mm, wanted.first().map_or(0, |k| k.level));
        let mut draws = vec![];
        for key in wanted {
            if let Some(t) = self.tiles.get_mut(&key) {
                self.clock += 1;
                t.used = self.clock;
                if flat && t.texture.is_none() {
                    t.texture = Some(ctx.load_texture(
                        format!("pdf-tile-{}", t.serial),
                        egui::ColorImage::from_rgba_unmultiplied([TILE as usize; 2], &t.image),
                        egui::TextureOptions::LINEAR,
                    ));
                }
                let x1 = (key.x + TILE).min(dims[0]);
                let y1 = (key.y + TILE).min(dims[1]);
                draws.push(DrawTile {
                    id: t.serial,
                    image: t.image.clone(),
                    texture: t.texture.as_ref().map(|t| t.id()),
                    bounds: [
                        key.x as f32 / dims[0] as f32,
                        key.y as f32 / dims[1] as f32,
                        x1 as f32 / dims[0] as f32,
                        y1 as f32 / dims[1] as f32,
                    ],
                    uv_max: [
                        (x1 - key.x) as f32 / TILE as f32,
                        (y1 - key.y) as f32 / TILE as f32,
                    ],
                });
            }
        }
        draws
    }
    fn poll(&mut self) {
        let Some(p) = &self.pending else { return };
        let result = match p.rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("PDF Worker остановлен".into()),
        };
        let key = self.pending.take().unwrap().key;
        #[cfg(target_arch = "wasm32")]
        if let Some(worker) = &mut self.worker {
            worker.touch();
        }
        match result {
            Ok(image) if image.len() == (TILE * TILE * 4) as usize => {
                if !self
                    .views
                    .get(&key.owner)
                    .is_some_and(|v| v.wanted.contains(&key))
                {
                    return;
                }
                while self.tiles.len() >= CAPACITY {
                    let oldest = *self.tiles.iter().min_by_key(|(_, t)| t.used).unwrap().0;
                    self.tiles.remove(&oldest);
                }
                self.clock += 1;
                self.serial += 1;
                self.tiles.insert(
                    key,
                    Tile {
                        image: Arc::new(image),
                        texture: None,
                        serial: (1 << 63) + self.serial,
                        used: self.clock,
                    },
                );
            }
            _ => {
                self.failed.insert((key.owner, key.token));
                #[cfg(target_arch = "wasm32")]
                {
                    self.worker = None;
                }
            }
        }
    }
    fn start(
        &mut self,
        key: Key,
        source: Arc<Vec<u8>>,
        ctx: egui::Context,
    ) -> mpsc::Receiver<Result<Vec<u8>, String>> {
        let (tx, rx) = mpsc::channel();
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(|| {
                TileDocument::open(source.as_ref().clone())?
                    .render(key.page, key.level, key.x, key.y)
            })
            .unwrap_or_else(|_| Err("Ошибка растеризации PDF".into()));
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        #[cfg(target_arch = "wasm32")]
        {
            if self.worker.as_ref().is_some_and(|w| w.token != key.token) {
                self.worker = None;
            }
            if self.worker.is_none() {
                self.worker = browser::Worker::new(key.token).ok();
            }
            if let Some(w) = &mut self.worker {
                w.render(key, &source, tx, ctx);
            } else {
                let _ = tx.send(Err("Web Worker PDF недоступен".into()));
            }
        }
        rx
    }
}
fn page_pixels(size: [f64; 2], level: u8) -> [u32; 2] {
    let scale = (2048u32 << level) as f64 / size[0].max(size[1]);
    size.map(|v| (v * scale).ceil().max(1.) as u32)
}
fn visible_tiles(
    owner: u64,
    token: usize,
    page: u32,
    size: [f64; 2],
    corners: [Pos2; 4],
    rect: Rect,
    ppp: f32,
    budget: usize,
) -> Vec<Key> {
    let dx = corners[2] - corners[3];
    let dy = corners[0] - corners[3];
    let det = dx.x * dy.y - dx.y * dy.x;
    if !det.is_finite() || det.abs() < 0.01 || size.iter().any(|s| !s.is_finite() || *s <= 0.) {
        return vec![];
    }
    let projected_density =
        (dx.length() as f64 / size[0]).max(dy.length() as f64 / size[1]) * ppp as f64;
    let ratio = projected_density * size[0].max(size[1]) / 2048.;
    if ratio <= 1. {
        return vec![];
    }
    let mut level = ratio.log2().ceil().clamp(1., 10.) as u8;
    let inverse = |p: Pos2| {
        let d = p - corners[3];
        [
            (d.x * dy.y - d.y * dy.x) / det,
            (dx.x * d.y - dx.y * d.x) / det,
        ]
    };
    let q = [
        rect.left_top(),
        rect.right_top(),
        rect.right_bottom(),
        rect.left_bottom(),
    ]
    .map(inverse);
    let min = [0, 1].map(|i| {
        q.iter()
            .map(|p| p[i])
            .fold(f32::INFINITY, f32::min)
            .clamp(0., 1.)
    });
    let max = [0, 1].map(|i| {
        q.iter()
            .map(|p| p[i])
            .fold(f32::NEG_INFINITY, f32::max)
            .clamp(0., 1.)
    });
    if min[0] >= max[0] || min[1] >= max[1] {
        return vec![];
    }
    loop {
        let dims = page_pixels(size, level);
        let lo = [0, 1].map(|i| (min[i] * dims[i] as f32 / TILE as f32).floor() as u32);
        let hi = [0, 1].map(|i| (max[i] * dims[i] as f32 / TILE as f32).ceil() as u32);
        let count = (hi[0] - lo[0]) as u64 * (hi[1] - lo[1]) as u64;
        if level == 0 {
            return vec![];
        }
        if count <= budget as u64 {
            let mut out = vec![];
            for y in lo[1]..hi[1] {
                for x in lo[0]..hi[0] {
                    out.push(Key {
                        owner,
                        token,
                        page,
                        level,
                        x: x * TILE,
                        y: y * TILE,
                    });
                }
            }
            let center = [(lo[0] + hi[0]) as f32 / 2., (lo[1] + hi[1]) as f32 / 2.];
            out.sort_by(|a, b| {
                let d = |k: &Key| {
                    (k.x as f32 / TILE as f32 + 0.5 - center[0])
                        .hypot(k.y as f32 / TILE as f32 + 0.5 - center[1])
                };
                d(a).total_cmp(&d(b))
            });
            return out;
        }
        if level == 0 {
            return vec![];
        }
        level -= 1;
    }
}
#[cfg(target_arch = "wasm32")]
mod browser {
    use super::*;
    use wasm_bindgen::{prelude::*, JsCast};
    #[wasm_bindgen(inline_js = r#"
export function pdfWorkerCreate(callback){
 const worker=new Worker(new URL('../../../pdf_worker.js',import.meta.url),{type:'module'});
 worker.onmessage=({data})=>callback(data.rgba||null,data.error||'');
 worker.onerror=e=>{e.preventDefault();callback(null,e.message||'PDF Worker failed');};
 worker.onmessageerror=()=>callback(null,'PDF Worker message failed');
 return worker;
}
export function pdfWorkerRender(worker,source,page,level,x,y){
 const message={page,level,x,y};
 if(source){message.source=source;worker.postMessage(message,[source.buffer]);}
 else worker.postMessage(message);
}
export function pdfWorkerStop(worker){worker.onmessage=null;worker.onerror=null;worker.onmessageerror=null;worker.terminate();}
"#)]
    extern "C" {
        #[wasm_bindgen(catch,js_name=pdfWorkerCreate)]
        fn create(callback: &js_sys::Function) -> Result<JsValue, JsValue>;
        #[wasm_bindgen(catch,js_name=pdfWorkerRender)]
        fn render(
            worker: &JsValue,
            source: &JsValue,
            page: u32,
            level: u8,
            x: u32,
            y: u32,
        ) -> Result<(), JsValue>;
        #[wasm_bindgen(js_name=pdfWorkerStop)]
        fn stop(worker: &JsValue);
    }
    type Delivery = std::rc::Rc<
        std::cell::RefCell<Option<(mpsc::Sender<Result<Vec<u8>, String>>, egui::Context)>>,
    >;
    pub struct Worker {
        worker: JsValue,
        _callback: Closure<dyn FnMut(JsValue, String)>,
        delivery: Delivery,
        pub token: usize,
        sent: bool,
        used: Instant,
    }
    impl Worker {
        pub fn new(token: usize) -> Result<Self, JsValue> {
            let delivery = Delivery::default();
            let cb = delivery.clone();
            let callback =
                Closure::<dyn FnMut(JsValue, String)>::new(move |rgba: JsValue, error: String| {
                    if let Some((tx, ctx)) = cb.borrow_mut().take() {
                        let result = if error.is_empty() {
                            Ok(js_sys::Uint8Array::new(&rgba).to_vec())
                        } else {
                            Err(error)
                        };
                        let _ = tx.send(result);
                        ctx.request_repaint();
                    }
                });
            let worker = create(callback.as_ref().unchecked_ref())?;
            Ok(Self {
                worker,
                _callback: callback,
                delivery,
                token,
                sent: false,
                used: Instant::now(),
            })
        }
        pub fn touch(&mut self) {
            self.used = Instant::now();
        }
        pub fn idle(&self) -> Duration {
            self.used.elapsed()
        }
        pub fn render(
            &mut self,
            key: Key,
            source: &[u8],
            tx: mpsc::Sender<Result<Vec<u8>, String>>,
            ctx: egui::Context,
        ) {
            self.used = Instant::now();
            *self.delivery.borrow_mut() = Some((tx, ctx));
            let data = if self.sent {
                JsValue::NULL
            } else {
                js_sys::Uint8Array::from(source).into()
            };
            if let Err(e) = render(&self.worker, &data, key.page, key.level, key.x, key.y) {
                if let Some((tx, ctx)) = self.delivery.borrow_mut().take() {
                    let _ = tx.send(Err(format!("PDF Worker: {e:?}")));
                    ctx.request_repaint();
                }
            }
            self.sent = true;
        }
    }
    impl Drop for Worker {
        fn drop(&mut self) {
            stop(&self.worker);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key(x: u32) -> Key {
        Key {
            owner: 1,
            token: 1,
            page: 1,
            level: 3,
            x: x * TILE,
            y: 0,
        }
    }
    fn patch(bounds: [f32; 4]) -> DrawTile {
        DrawTile {
            id: 0,
            image: Arc::new(vec![]),
            texture: None,
            bounds,
            uv_max: [1.; 2],
        }
    }
    #[test]
    fn transparent_preview_and_refinement_partition_rotated_page_without_overlap() {
        let tiles = [
            patch([0.1, 0.2, 0.4, 0.6]),
            patch([0.4, 0.2, 0.7, 0.6]),
            patch([0.2, 0.6, 0.8, 1.]),
        ];
        let regions = base_regions(&tiles);
        let area = |r: [f32; 4]| (r[2] - r[0]) * (r[3] - r[1]);
        assert!(
            (regions.iter().copied().map(area).sum::<f32>()
                + tiles.iter().map(|t| area(t.bounds)).sum::<f32>()
                - 1.)
                .abs()
                < 1e-6
        );
        for a in &regions {
            for t in &tiles {
                let b = t.bounds;
                assert!(a[2] <= b[0] || a[0] >= b[2] || a[3] <= b[1] || a[1] >= b[3]);
            }
        }
        let p = [
            Pos2::new(10., 20.),
            Pos2::new(50., 60.),
            Pos2::new(30., 80.),
            Pos2::new(-10., 40.),
        ];
        assert_eq!(quad(p, [0., 0., 1., 1.]), p);
    }
    #[test]
    fn zoom_levels_and_visible_tiles_are_bounded_even_at_extreme_zoom() {
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(900., 600.));
        for zoom in [1., 2., 10., 1000., 100_000.] {
            let w = 2048. * zoom;
            let h = w * 0.5;
            let p = [
                Pos2::new(450. - w / 2., 300. + h / 2.),
                Pos2::new(450. + w / 2., 300. + h / 2.),
                Pos2::new(450. + w / 2., 300. - h / 2.),
                Pos2::new(450. - w / 2., 300. - h / 2.),
            ];
            let wanted = visible_tiles(1, 1, 1, [200., 100.], p, rect, 2., CAPACITY);
            assert!(wanted.len() <= CAPACITY);
            for k in wanted {
                assert!(k.level <= 10);
                assert_eq!(k.x % TILE, 0);
                assert_eq!(k.y % TILE, 0);
            }
        }
        let p = [
            Pos2::new(0., 300.),
            Pos2::new(600., 300.),
            Pos2::new(600., 0.),
            Pos2::ZERO,
        ];
        assert!(visible_tiles(1, 1, 1, [200., 100.], p, rect, 1., CAPACITY).is_empty());
        assert!(
            visible_tiles(1, 1, 1, [200., 100.], [Pos2::ZERO; 4], rect, 2., CAPACITY).is_empty()
        );
    }
    #[test]
    fn lru_budget_is_global_and_obsolete_results_do_not_enter_cache() {
        let mut c = Cache::default();
        c.retain(&[1]);
        c.views.insert(
            1,
            View {
                signature: vec![],
                changed: Instant::now(),
                _source: Arc::new(vec![]),
                wanted: (0..20).map(key).collect(),
            },
        );
        for x in 0..20 {
            let (tx, rx) = mpsc::channel();
            c.pending = Some(Pending { key: key(x), rx });
            tx.send(Ok(vec![255; (TILE * TILE * 4) as usize])).unwrap();
            c.poll();
            assert!(c.tiles.values().map(|t| t.image.len()).sum::<usize>() <= 8 * 1024 * 1024);
        }
        assert_eq!(c.tiles.len(), CAPACITY);
        assert!(!c.tiles.contains_key(&key(0)));
        c.views.get_mut(&1).unwrap().wanted.clear();
        let (tx, rx) = mpsc::channel();
        c.pending = Some(Pending { key: key(21), rx });
        tx.send(Ok(vec![0; (TILE * TILE * 4) as usize])).unwrap();
        c.poll();
        assert!(!c.tiles.contains_key(&key(21)));
        c.retain(&[]);
        assert!(c.tiles.is_empty() && c.views.is_empty());
    }
    #[test]
    fn moving_camera_defers_jobs_and_stationary_view_reuses_completed_tile() {
        let ctx = egui::Context::default();
        let mut u =
            super::super::underlay::from_pdf_page(super::super::pdf_import::test_pdf(1), "test", 0)
                .unwrap();
        u.id = 1;
        let p = [
            Pos2::new(-1600., 1600.),
            Pos2::new(2400., 1600.),
            Pos2::new(2400., -400.),
            Pos2::new(-1600., -400.),
        ];
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(500., 400.));
        let mut c = Cache::default();
        c.retain(&[1]);
        assert!(c.draw(&u, p, rect, &ctx, false).is_empty());
        assert!(c.pending.is_none());
        c.views.get_mut(&1).unwrap().changed = Instant::now() - SETTLE;
        c.draw(&u, p, rect, &ctx, false);
        let pending = c.pending.take().expect("one background job after settling");
        let result = pending
            .rx
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
            .unwrap();
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(result)).unwrap();
        c.pending = Some(Pending {
            key: pending.key,
            rx,
        });
        let draws = c.draw(&u, p, rect, &ctx, false);
        assert!(!draws.is_empty());
        assert_eq!(draws[0].image.len(), (TILE * TILE * 4) as usize);
        // Consume the next job, if another visible tile was requested, then verify no job for an already cached region.
        if let Some(next) = c.pending.take() {
            let _ = next.rx.recv_timeout(Duration::from_secs(30)).unwrap();
        }
        let saved = c.tiles.len();
        let shifted = p.map(|p| p + egui::vec2(10., 0.));
        c.draw(&u, shifted, rect, &ctx, false);
        assert!(c.pending.is_none());
        assert_eq!(c.tiles.len(), saved);
    }
}
