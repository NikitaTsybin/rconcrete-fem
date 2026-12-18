//! LIR jobs share the same Rust parser/reconstruction in EXE and an isolated web worker.
use super::*;
#[cfg(test)]
#[path = "lir_job_tests.rs"]
mod tests;

pub(super) type Parsed = (
    lir_asp_parser::Model,
    lir_asp_parser::stamp_loads::Report,
    lir_asp_parser::physical_loads::Report,
);

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Summary {
    pub nodes: usize,
    pub elements: usize,
    pub inactive: usize,
    pub skipped: usize,
    pub stamps: usize,
    pub physical: usize,
    pub cases: usize,
}
impl Summary {
    pub fn new((raw, stamps, physical): &Parsed) -> Self {
        Self {
            nodes: raw.nodes.len(),
            elements: raw.elements.len(),
            inactive: raw.inactive_elements,
            skipped: raw.skipped_unknown.values().sum(),
            stamps: stamps.stamps.len(),
            physical: physical.records.len(),
            cases: physical.cases.len(),
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct Options {
    pub name: String,
    pub unit: f64,
    pub units: crate::plan_trace::loads::ForceUnits,
    pub gravity: f64,
    pub rounding: Option<f64>,
    pub selected: Option<Vec<f64>>,
    pub tolerance: f64,
    pub vertical_tolerance: f64,
    pub loads: bool,
}

pub(super) fn parse(bytes: &[u8], progress: &dyn Fn(&str)) -> Result<Parsed, String> {
    progress("Чтение узлов, КЭ и жёсткостей LIR…");
    let model = lir_asp_parser::read_model(bytes)?;
    progress("Чтение исходных контуров нагрузок…");
    let stamps = lir_asp_parser::stamp_loads::read(bytes).unwrap_or_else(|error| {
        lir_asp_parser::stamp_loads::Report {
            stamps: vec![],
            notes: vec![format!("Нагрузки LIR не прочитаны: {error}")],
        }
    });
    progress("Чтение загружений и физических нагрузок…");
    let physical = lir_asp_parser::physical_loads::read_uniform(bytes).unwrap_or_else(|error| {
        lir_asp_parser::physical_loads::Report::empty(format!(
            "Физические нагрузки LIR не прочитаны: {error}"
        ))
    });
    Ok((model, stamps, physical))
}

pub(super) fn restore(
    raw: &lir_asp_parser::Model,
    stamps: Option<&lir_asp_parser::stamp_loads::Report>,
    physical: Option<&lir_asp_parser::physical_loads::Report>,
    options: Options,
    progress: &dyn Fn(&str),
) -> Result<Recovered, String> {
    let mut result = recover_with_progress(
        raw,
        options.name,
        options.unit,
        options.units,
        options.gravity,
        options.rounding,
        options.selected,
        options.tolerance,
        options.vertical_tolerance,
        progress,
    )?;
    if options.loads {
        if let Some(stamps) = stamps {
            progress("Восстановление исходных нагрузок…");
            append_stamp_loads(
                &mut result,
                stamps,
                options.rounding,
                physical.map(|report| (raw, report)),
            );
        }
        if let Some(physical) = physical {
            progress("Восстановление нагрузок по КЭ и загружений…");
            append_uniform_loads(
                &mut result,
                raw,
                physical,
                options.rounding,
                options.tolerance,
            );
        }
    }
    progress("Подготовка отчёта импорта…");
    Ok(result)
}

#[cfg(target_arch = "wasm32")]
thread_local! { static SOURCE: std::cell::RefCell<Option<Parsed>> = const { std::cell::RefCell::new(None) }; }

#[cfg(target_arch = "wasm32")]
pub(crate) fn lir_worker_read(
    bytes: Vec<u8>,
    progress: &js_sys::Function,
) -> Result<String, wasm_bindgen::JsValue> {
    SOURCE.with(|s| s.borrow_mut().take());
    let notify = |stage: &str| {
        let _ = progress.call1(&wasm_bindgen::JsValue::NULL, &stage.into());
    };
    let parsed = parse(&bytes, &notify).map_err(|e| wasm_bindgen::JsValue::from_str(&e))?;
    let summary = serde_json::to_string(&Summary::new(&parsed))
        .map_err(|e| wasm_bindgen::JsValue::from_str(&e.to_string()))?;
    SOURCE.with(|s| *s.borrow_mut() = Some(parsed));
    Ok(summary)
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn lir_worker_recover(
    options: &str,
    progress: &js_sys::Function,
) -> Result<Vec<u8>, wasm_bindgen::JsValue> {
    let run = || -> Result<Vec<u8>, String> {
        let options: Options = serde_json::from_str(options).map_err(|e| e.to_string())?;
        let notify = |stage: &str| {
            let _ = progress.call1(&wasm_bindgen::JsValue::NULL, &stage.into());
        };
        SOURCE.with(|source| {
            let source = source.borrow();
            let (raw, stamps, physical) = source.as_ref().ok_or("Сначала прочитайте файл LIR")?;
            let recovered = restore(raw, Some(stamps), Some(physical), options, &notify)?;
            serde_json::to_vec(&recovered).map_err(|e| e.to_string())
        })
    };
    run().map_err(|e| wasm_bindgen::JsValue::from_str(&e))
}

#[cfg(target_arch = "wasm32")]
pub(super) mod browser {
    use super::*;
    use std::{cell::RefCell, rc::Rc};
    use wasm_bindgen::{prelude::*, JsCast};

    #[wasm_bindgen(inline_js = r#"
export function startLirWorker(bytes, callback) {
 const worker = new Worker(new URL('../../../lir_worker.js', import.meta.url), {type:'module'});
 const handle = {worker, failed:false};
 const fail = message => { if(!handle.failed){handle.failed=true;worker.terminate();callback('error',String(message));} };
 worker.onerror = event => {event.preventDefault();fail(event.message || 'Ошибка фонового импорта LIR');};
 worker.onmessageerror = () => fail('Не удалось прочитать сообщение импорта LIR');
 worker.onmessage = ({data}) => {if(!handle.failed) callback(data.kind,data.payload);};
 try {worker.postMessage({kind:'read', bytes}, [bytes.buffer]);}
 catch(error) {worker.terminate();throw error;}
 return handle;
}
export function recoverLirWorker(handle, text) {
 if(handle.failed) throw new Error('Фоновый импорт остановлен. Откройте LIR заново.');
 handle.worker.postMessage({kind:'recover', text});
}
export function stopLirWorker(handle) {
 handle.failed=true;
 handle.worker.onmessage=null;handle.worker.onerror=null;handle.worker.onmessageerror=null;
 handle.worker.terminate();
}"#)]
    extern "C" {
        #[wasm_bindgen(catch, js_name=startLirWorker)]
        fn start(
            bytes: &js_sys::Uint8Array,
            callback: &js_sys::Function,
        ) -> Result<JsValue, JsValue>;
        #[wasm_bindgen(catch, js_name=recoverLirWorker)]
        fn recover(worker: &JsValue, text: &str) -> Result<(), JsValue>;
        #[wasm_bindgen(js_name=stopLirWorker)]
        fn stop(worker: &JsValue);
    }
    pub(crate) struct Handle {
        worker: JsValue,
        sender: Rc<RefCell<mpsc::Sender<Event>>>,
        _callback: Closure<dyn FnMut(String, JsValue)>,
    }
    impl Handle {
        pub fn read(
            bytes: Vec<u8>,
            ctx: egui::Context,
        ) -> Result<(Self, mpsc::Receiver<Event>), String> {
            let (tx, rx) = mpsc::channel();
            let sender = Rc::new(RefCell::new(tx));
            let output = sender.clone();
            let callback = Closure::<dyn FnMut(String, JsValue)>::new(
                move |kind: String, payload: JsValue| {
                    let event = match kind.as_str() {
                        "progress" => Event::Progress(payload.as_string().unwrap_or_default()),
                        "parsed" => match serde_json::from_str::<Summary>(
                            &payload.as_string().unwrap_or_default(),
                        ) {
                            Ok(summary) => Event::Summary(summary),
                            Err(error) => Event::Failed(format!("Отчёт чтения LIR: {error}")),
                        },
                        "recovered" => Event::Recovered(
                            serde_json::from_slice(&js_sys::Uint8Array::new(&payload).to_vec())
                                .map_err(|e| format!("Результат импорта LIR: {e}")),
                        ),
                        _ => Event::Failed(
                            payload
                                .as_string()
                                .unwrap_or_else(|| "Ошибка фонового импорта LIR".into()),
                        ),
                    };
                    let _ = output.borrow().send(event);
                    ctx.request_repaint();
                },
            );
            let worker = start(
                &js_sys::Uint8Array::from(bytes.as_slice()),
                callback.as_ref().unchecked_ref(),
            )
            .map_err(|e| format!("Запуск импорта LIR: {e:?}"))?;
            Ok((
                Self {
                    worker,
                    sender,
                    _callback: callback,
                },
                rx,
            ))
        }
        pub fn recover(&mut self, options: &Options) -> Result<mpsc::Receiver<Event>, String> {
            let text = serde_json::to_string(options).map_err(|e| e.to_string())?;
            let (tx, rx) = mpsc::channel();
            *self.sender.borrow_mut() = tx;
            recover(&self.worker, &text).map_err(|e| format!("Восстановление LIR: {e:?}"))?;
            Ok(rx)
        }
    }
    impl Drop for Handle {
        fn drop(&mut self) {
            stop(&self.worker);
        }
    }
}
