//! Bounded vector-page cache. Analysis runs once per source/page, independently of the camera.
use super::{
    pdf_vector::{self, Mesh},
    underlay::{Data, Underlay},
};
use eframe::egui;
use std::{
    collections::BTreeMap,
    sync::{mpsc, Arc},
    time::Duration,
};
// All vector pages share one budget. Raster tiles have an independent 8 MiB cache.
const BUDGET: usize = pdf_vector::PAGE_BYTES;
struct Entry {
    source: Arc<Vec<u8>>,
    page: u32,
    state: State,
    used: u64,
}
enum State {
    Waiting,
    Ready(Arc<Mesh>),
    Raster(String),
}
struct Pending {
    owner: u64,
    token: usize,
    page: u32,
    rx: mpsc::Receiver<Result<Mesh, String>>,
    #[cfg(target_arch = "wasm32")]
    _worker: Option<browser::Worker>,
}
pub enum Display {
    Pending,
    Vector(Arc<Mesh>),
    Raster,
}
#[derive(Default)]
pub struct Cache {
    entries: BTreeMap<u64, Entry>,
    pending: Option<Pending>,
    clock: u64,
    pub drawn: Vec<u64>,
}
impl Cache {
    #[cfg(test)]
    pub(super) fn insert_test_page(&mut self, u: &Underlay, mesh: Mesh) {
        let Data::Pdf {
            source: Some(source),
            page,
            ..
        } = &u.data
        else {
            unreachable!()
        };
        self.entries.insert(
            u.id,
            Entry {
                source: source.clone(),
                page: *page,
                state: State::Ready(Arc::new(mesh)),
                used: 0,
            },
        );
    }
    pub fn description(&self, u: &Underlay, enabled: bool) -> String {
        if !enabled {
            return "Растровое отображение (выбрано пользователем)".into();
        }
        if matches!(&u.data, Data::Pdf { source: None, .. }) {
            return "Растровое отображение: исходный PDF не сохранён".into();
        }
        match self.entries.get(&u.id).map(|e| &e.state) {
            Some(State::Ready(mesh)) if mesh.snap_lines.omitted => {
                "Векторное отображение. Превышен лимит геометрии привязок".into()
            }
            Some(State::Ready(mesh)) if !mesh.images.is_empty() => {
                "Смешанное: вектор и растровые вставки".into()
            }
            Some(State::Ready(_)) => "Векторное отображение".into(),
            Some(State::Raster(reason)) => format!("Растровый резерв: {reason}"),
            _ => "Подготовка векторного отображения…".into(),
        }
    }

    pub(super) fn ready(&self, u: &Underlay) -> Option<&Mesh> {
        let Data::Pdf {
            source: Some(source),
            page,
            ..
        } = &u.data
        else {
            return None;
        };
        let entry = self.entries.get(&u.id)?;
        if entry.page != *page || !Arc::ptr_eq(source, &entry.source) {
            return None;
        }
        match &entry.state {
            State::Ready(mesh) => Some(mesh),
            _ => None,
        }
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub fn begin(&mut self, live: &[u64]) {
        self.drawn.clear();
        self.entries.retain(|id, _| live.contains(id));
        #[cfg(target_arch = "wasm32")]
        if self
            .pending
            .as_ref()
            .is_some_and(|p| !live.contains(&p.owner))
        {
            self.pending = None;
        }
        self.poll();
    }
    pub fn maintenance(&mut self, ctx: &egui::Context, visible: bool) {
        if !visible {
            self.begin(&[]);
        }
        self.poll();
        if self.pending.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }
    fn poll(&mut self) {
        let Some(p) = &self.pending else { return };
        let result = match p.rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("PDF: обработчик остановлен".into()),
        };
        let p = self.pending.take().unwrap();
        let Some(e) = self.entries.get(&p.owner) else {
            return;
        };
        if Arc::as_ptr(&e.source) as usize != p.token || e.page != p.page {
            return;
        }
        let state = match result {
            Ok(mesh) if mesh.bytes() <= pdf_vector::PAGE_BYTES => State::Ready(Arc::new(mesh)),
            Ok(_) => State::Raster("Превышен лимит геометрии".into()),
            Err(reason) => State::Raster(reason),
        };
        self.entries.get_mut(&p.owner).unwrap().state = state;
        while self.bytes() > BUDGET {
            let id = *self
                .entries
                .iter()
                .filter(|(_, e)| matches!(e.state, State::Ready(_)))
                .min_by_key(|(_, e)| e.used)
                .unwrap()
                .0;
            self.entries.get_mut(&id).unwrap().state =
                State::Raster("Ограничение кеша/обработчика".into());
        }
    }
    fn bytes(&self) -> usize {
        self.entries
            .values()
            .map(|e| {
                if let State::Ready(m) = &e.state {
                    m.bytes()
                } else {
                    0
                }
            })
            .sum()
    }
    pub fn get(&mut self, u: &Underlay, ctx: &egui::Context) -> Display {
        let Data::Pdf {
            source: Some(source),
            page,
            ..
        } = &u.data
        else {
            return Display::Raster;
        };
        self.clock += 1;
        let token = Arc::as_ptr(source) as usize;
        let e = self.entries.entry(u.id).or_insert_with(|| Entry {
            source: source.clone(),
            page: *page,
            state: State::Waiting,
            used: self.clock,
        });
        if !Arc::ptr_eq(&e.source, source) || e.page != *page {
            *e = Entry {
                source: source.clone(),
                page: *page,
                state: State::Waiting,
                used: self.clock,
            };
        }
        e.used = self.clock;
        match &e.state {
            State::Ready(mesh) => {
                if self.drawn.len() >= 2 {
                    return Display::Raster;
                }
                self.drawn.push(u.id);
                return Display::Vector(mesh.clone());
            }
            State::Raster(_) => return Display::Raster,
            State::Waiting => {}
        }
        if self.pending.is_none() {
            let (tx, rx) = mpsc::channel();
            #[cfg(not(target_arch = "wasm32"))]
            {
                let source = source.clone();
                let ctx = ctx.clone();
                let page = *page;
                std::thread::spawn(move || {
                    let result = std::panic::catch_unwind(|| {
                        pdf_vector::extract(source.as_ref().clone(), page)
                    })
                    .unwrap_or_else(|_| Err("PDF: ошибка векторной обработки".into()));
                    let _ = tx.send(result);
                    ctx.request_repaint();
                });
            }
            #[cfg(target_arch = "wasm32")]
            let worker = match browser::Worker::new(source, *page, tx, ctx.clone()) {
                Ok(w) => Some(w),
                Err(_) => {
                    self.entries.get_mut(&u.id).unwrap().state =
                        State::Raster("Ограничение кеша/обработчика".into());
                    None
                }
            };
            self.pending = Some(Pending {
                owner: u.id,
                token,
                page: *page,
                rx,
                #[cfg(target_arch = "wasm32")]
                _worker: worker,
            });
        }
        ctx.request_repaint_after(Duration::from_millis(50));
        Display::Pending
    }
}
#[cfg(target_arch = "wasm32")]
mod browser {
    use super::*;
    use wasm_bindgen::{prelude::*, JsCast};
    #[wasm_bindgen(inline_js = r#"
export function pdfVectorStart(source,page,callback){
 const w=new Worker(new URL('../../../pdf_worker.js',import.meta.url),{type:'module'});
 w.onmessage=({data})=>callback(data.vector||null,data.error||'');
 w.onerror=e=>{e.preventDefault();callback(null,e.message||'PDF vector Worker failed');};
 w.onmessageerror=()=>callback(null,'PDF vector Worker message failed');
 w.postMessage({kind:'vector',source,page},[source.buffer]);return w;
}
export function pdfVectorStop(w){w.onmessage=null;w.onerror=null;w.onmessageerror=null;w.terminate();}
"#)]
    extern "C" {
        #[wasm_bindgen(catch,js_name=pdfVectorStart)]
        fn start(
            source: &js_sys::Uint8Array,
            page: u32,
            callback: &js_sys::Function,
        ) -> Result<JsValue, JsValue>;
        #[wasm_bindgen(js_name=pdfVectorStop)]
        fn stop(worker: &JsValue);
    }
    pub struct Worker {
        worker: JsValue,
        _callback: Closure<dyn FnMut(JsValue, String)>,
    }
    impl Worker {
        pub fn new(
            source: &[u8],
            page: u32,
            tx: mpsc::Sender<Result<Mesh, String>>,
            ctx: egui::Context,
        ) -> Result<Self, JsValue> {
            let mut tx = Some(tx);
            let callback =
                Closure::<dyn FnMut(JsValue, String)>::new(move |data: JsValue, error: String| {
                    if let Some(tx) = tx.take() {
                        let result = if error.is_empty() {
                            Mesh::decode(&js_sys::Uint8Array::new(&data).to_vec())
                        } else {
                            Err(error)
                        };
                        let _ = tx.send(result);
                        ctx.request_repaint();
                    }
                });
            let worker = start(
                &js_sys::Uint8Array::from(source),
                page,
                callback.as_ref().unchecked_ref(),
            )?;
            Ok(Self {
                worker,
                _callback: callback,
            })
        }
    }
    impl Drop for Worker {
        fn drop(&mut self) {
            stop(&self.worker);
        }
    }
}
