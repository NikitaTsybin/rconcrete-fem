use super::*;
use std::time::Duration;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_time::Instant;

#[wasm_bindgen(module = "/src/revit_bridge.js")]
extern "C" {
    #[wasm_bindgen(js_name = revitBridgeRequest)]
    fn request(method: &str, path: &str, token: &str, body: &str) -> js_sys::Promise;
}

#[derive(Deserialize)]
struct Credentials {
    code: String,
    token: String,
}

#[derive(Deserialize)]
struct Change {
    revision: u64,
    change_id: String,
    model: Model,
}

#[derive(Deserialize)]
struct Revision {
    revision: u64,
}

struct Publication {
    model: Model,
    skipped: usize,
    change_id: Option<String>,
    changed: usize,
}

enum Request {
    Start,
    Publish,
    Read,
    Discard,
    Close,
}

#[derive(Default)]
pub(in super::super) struct State {
    session: Option<Credentials>,
    pending: Option<(Request, mpsc::Receiver<Result<String, String>>)>,
    publication: Option<Publication>,
    published: Option<Model>,
    received: Option<Change>,
    revision: u64,
    read_before_publish: bool,
    message: String,
    next_poll: Option<Instant>,
}

impl State {
    fn start(
        &mut self,
        ctx: &egui::Context,
        action: Request,
        method: &str,
        tail: &str,
        body: &str,
    ) {
        let (path, token) = self.session.as_ref().map_or_else(
            || (String::new(), ""),
            |session| (format!("/{}{tail}", session.code), session.token.as_str()),
        );
        let promise = request(method, &path, token, body);
        let (send, recv) = mpsc::channel();
        let ctx = ctx.clone();
        self.pending = Some((action, recv));
        spawn_local(async move {
            let result = JsFuture::from(promise)
                .await
                .map_err(|error| {
                    js_sys::Reflect::get(&error, &JsValue::from_str("message"))
                        .ok()
                        .and_then(|v| v.as_string())
                        .unwrap_or_else(|| "соединение с сервером прервано".into())
                })
                .and_then(|v| v.as_string().ok_or_else(|| "пустой ответ сервера".into()));
            let _ = send.send(result);
            ctx.request_repaint();
        });
    }

    fn send_publication(&mut self, ctx: &egui::Context) {
        let Some(p) = &self.publication else { return };
        let mut payload = serde_json::json!({ "revision": self.revision, "model": p.model });
        if let Some(id) = &p.change_id {
            payload["change_id"] = serde_json::json!(id);
        }
        self.start(ctx, Request::Publish, "PUT", "/model", &payload.to_string());
    }
}

impl App {
    fn revit_update_blocked(&self, ctx: &egui::Context) -> bool {
        self.input_locked
            || self.mesh_job.is_some()
            || self.analysis_job.is_some()
            || self.drag.is_some()
            || !self.draft.is_empty()
            || self.clipboard_op.is_some()
            || self.scaling_op.is_some()
            || self.underlay_drag.is_some()
            || ctx.input(|i| i.pointer.primary_down())
            || (ctx.egui_wants_keyboard_input() && ctx.input(|i| i.raw.focused))
    }
    pub(in super::super) fn revit_bridge_controls(&mut self, ui: &mut egui::Ui) {
        ui.collapsing("Revit / Dynamo", |ui| {
            let state = &mut self.revit_bridge;
            let ready = state.pending.is_none();
            if let Some(session) = &state.session {
                if state.revision > 0 {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Код");
                        ui.add(egui::Label::new(session.code.as_str()).selectable(true));
                        if ui.button("Скопировать код").clicked() {
                            ui.ctx().copy_text(session.code.clone());
                        }
                    });
                }
                let retry = state.publication.is_some()
                    && ui
                        .add_enabled(ready, egui::Button::new("Повторить отправку"))
                        .clicked();
                if ui
                    .add_enabled(ready, egui::Button::new("Завершить обмен"))
                    .clicked()
                {
                    state.start(ui.ctx(), Request::Close, "DELETE", "", "");
                } else if retry {
                    state.send_publication(ui.ctx());
                } else if let Some(change) = &state.received {
                    let tail = format!("/changes/{}", change.change_id);
                    if ui
                        .add_enabled(ready, egui::Button::new("Отклонить изменения"))
                        .clicked()
                    {
                        state.start(ui.ctx(), Request::Discard, "DELETE", &tail, "");
                    } else if ui
                        .add_enabled(ready, egui::Button::new("Повторить применение"))
                        .clicked()
                    {
                        self.apply_revit_change(ui.ctx());
                    }
                }
            } else if ui
                .add_enabled(
                    ready && self.building.enabled,
                    egui::Button::new("Начать обмен"),
                )
                .clicked()
            {
                state.start(ui.ctx(), Request::Start, "POST", "", "");
                state.message = "Создаётся код обмена…".into();
            }
            if !self.revit_bridge.message.is_empty() {
                ui.add(egui::Label::new(&self.revit_bridge.message).wrap());
            }
        });
    }

    fn publish_revit_geometry(&mut self, ctx: &egui::Context) {
        let (model, skipped) = Model::from_app(self, &self.revit_identity.links);
        self.revit_bridge.publication = Some(Publication {
            model,
            skipped,
            change_id: None,
            changed: 0,
        });
        self.revit_bridge.send_publication(ctx);
    }

    fn apply_revit_change(&mut self, ctx: &egui::Context) {
        let Some(change) = self.revit_bridge.received.take() else {
            return;
        };
        let (current, _) = Model::from_app(self, &self.revit_identity.links);
        let result = if self.revit_update_blocked(ctx) {
            Err("Изменения Revit ожидают завершения редактирования/расчёта и снятия блокировки исходных данных.".into())
        } else if change.revision != self.revit_bridge.revision
            || (change.model.sync.direction != "revit2fem"
                && self.revit_bridge.published.as_ref() != Some(&current))
        {
            Err("Геометрия FEM изменилась после публикации. Верните исходную геометрию или начните обмен с новым кодом.".into())
        } else {
            let mut links = self.revit_identity.links.clone();
            let result = self.merge_revit_geometry(&current, change.model.clone(), &mut links);
            if result.is_ok() {
                self.revit_identity.links = links;
            }
            result
        };
        match result {
            Ok(changed) => {
                let (model, skipped) = Model::from_app(self, &self.revit_identity.links);
                self.revit_bridge.publication = Some(Publication {
                    model,
                    skipped,
                    change_id: Some(change.change_id),
                    changed,
                });
                self.revit_bridge.send_publication(ctx);
            }
            Err(message) => {
                self.revit_bridge.message = message;
                self.revit_bridge.received = Some(change);
            }
        }
    }

    pub(in super::super) fn poll_revit_bridge(&mut self, ctx: &egui::Context) {
        let state = &mut self.revit_bridge;
        if let Some((_, pending)) = &state.pending {
            let result = match pending.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => Err("соединение прервано".into()),
            };
            let (action, _) = state.pending.take().unwrap();
            state.next_poll = Some(Instant::now() + Duration::from_millis(500));
            match (action, result) {
                (Request::Start, Ok(json)) => match serde_json::from_str(&json) {
                    Ok(credentials) => {
                        state.session = Some(credentials);
                        self.publish_revit_geometry(ctx);
                    }
                    Err(_) => state.message = "Сервер вернул некорректный код обмена.".into(),
                },
                (Request::Publish, Ok(json)) => match serde_json::from_str::<Revision>(&json) {
                    Ok(revision) => {
                        let p = state.publication.take().unwrap();
                        state.revision = revision.revision;
                        state.message = if p.change_id.is_some() {
                            format!("Изменения Revit применены · элементов {}", p.changed)
                        } else {
                            format!("Геометрия опубликована · ревизия {}", state.revision)
                        };
                        if p.skipped > 0 {
                            state.message.push_str(&format!(
                                " · пропущено неподдерживаемых элементов {}",
                                p.skipped
                            ));
                        }
                        state.published = Some(p.model);
                    }
                    Err(_) => state.message = "Сервер не подтвердил публикацию.".into(),
                },
                (Request::Read, Ok(json)) if !json.is_empty() => {
                    state.read_before_publish = false;
                    match serde_json::from_str(&json) {
                        Ok(change) => {
                            state.received = Some(change);
                            self.apply_revit_change(ctx);
                        }
                        Err(_) => {
                            state.message = "Сервер вернул некорректные изменения Revit.".into()
                        }
                    }
                }
                (Request::Read, Ok(_)) => {
                    state.read_before_publish = false;
                }
                (Request::Publish, Err(e))
                    if e.starts_with("HTTP 409")
                        && state
                            .publication
                            .as_ref()
                            .is_some_and(|p| p.change_id.is_none()) =>
                {
                    state.publication = None;
                    state.read_before_publish = true;
                    state.message = "Ожидается сверка параллельных изменений Revit".into();
                }
                (Request::Discard, Ok(_)) => {
                    state.received = None;
                    state.message = "Изменения Revit отклонены.".into();
                }
                (Request::Close, Ok(_)) => self.revit_bridge = State::default(),
                (Request::Close | Request::Read, Err(e)) if e.starts_with("HTTP 404") => {
                    self.revit_bridge = State {
                        message: "Срок действия кода истёк. Начните обмен заново.".into(),
                        ..Default::default()
                    };
                }
                (_, Err(e)) => state.message = format!("Обмен Revit · {e}"),
                _ => {}
            }
        }
        let now = Instant::now();
        let state = &mut self.revit_bridge;
        if state.session.is_none() || state.revision == 0 || state.pending.is_some() {
            return;
        }
        let time = state.next_poll.unwrap_or(now);
        if time > now {
            ctx.request_repaint_after(time - now);
            return;
        }
        state.next_poll = Some(now + Duration::from_millis(500));
        let editing = self.revit_update_blocked(ctx);
        if self.revit_bridge.received.is_some() {
            if !editing {
                self.apply_revit_change(ctx);
            }
        } else if self.revit_bridge.publication.is_some() {
            self.revit_bridge.send_publication(ctx);
        } else if !editing
            && !self.revit_bridge.read_before_publish
            && self.revit_bridge.published.as_ref()
                != Some(&Model::from_app(self, &self.revit_identity.links).0)
        {
            self.publish_revit_geometry(ctx);
        } else {
            self.revit_bridge
                .start(ctx, Request::Read, "GET", "/changes", "");
        }
        ctx.request_repaint_after(Duration::from_millis(500));
    }
}
