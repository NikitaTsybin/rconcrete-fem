"""Experimental CPython3 controller. Model access runs in ExternalEvent.Execute."""
import queue
import copy
import sys
import threading
import time
import types
import uuid

FEM_SITE = "https://fem.rconcrete.ru"
_REGISTRY = "_rconcrete_fem_live_controller"


def external_wakeup(callback):
    clr.AddReference("RevitAPIUI")
    from Autodesk.Revit import UI
    handler = create_callback(callback, clr.GetClrType(UI.IExternalEventHandler), clr.GetClrType(UI.UIApplication))
    try:
        return UI.ExternalEvent.Create(handler), handler
    except Exception:
        release_callback(handler)
        raise


class LiveController:
    def __init__(self, site, code, realtime, direction=None):
        self.site, self.code = site, code
        self.build = globals().get("FEM_SYNC_BUILD", "development")
        self.session, _ = open_session(site, code)
        self.doc, uidoc = active_document()
        self.uiapp = DocumentManager.Instance.CurrentUIApplication
        self.realtime = bool(realtime)
        self.direction = direction
        self.stop_event = threading.Event()
        self.jobs, self.results = queue.Queue(maxsize=1), queue.Queue()
        self.inflight = False
        self.snapshot = None
        self.outbox = None
        self.waiting_revision = None
        self.next_poll = 0.
        self.changed_at = 0.
        self.dirty = True
        self.applying = False
        self.extra = set(uidoc.Selection.GetElementIds())
        self.revision = None
        self.project = None
        self.failed_revision = None
        self.failed_edit = None
        self.checkpoint = None
        self.status = "Подключение к FEM…"
        self.last_error = None
        self.rearmed = False
        self._subscriptions = []
        self._callback_roots = []
        self._events_ready = False
        self.external_event = None
        self.external_handler = None
        self.worker = threading.Thread(target=self.network_loop, name="FEM Dynamo exchange", daemon=True)

    def start(self):
        # Dynamo itself can execute inside UIApplication.Idling. Register only
        # the external event here; install document listeners on its first
        # Execute, after the current Dynamo/Idling callback has returned.
        try:
            self.external_event, self.external_handler = external_wakeup(self.on_external)
            self.worker.start()
            self.wake()
        except Exception:
            self.stop("Не удалось запустить обмен Revit")
            raise

    def attach_document_events(self):
        if self._events_ready:
            return
        from System import EventHandler
        from Autodesk.Revit.DB.Events import DocumentChangedEventArgs, DocumentClosingEventArgs
        try:
            for attribute, args_type, callback in [
                ("changed_handler", DocumentChangedEventArgs, self.on_changed),
                ("closing_handler", DocumentClosingEventArgs, self.on_closing),
            ]:
                delegate, root = event_callback(callback, EventHandler[args_type])
                self._callback_roots.append(root)
                setattr(self, attribute, delegate)
            bind_clr_event(self.uiapp.Application, "DocumentChanged", self.changed_handler)
            self._subscriptions.append("changed")
            bind_clr_event(self.uiapp.Application, "DocumentClosing", self.closing_handler)
            self._subscriptions.append("closing")
            self._events_ready = True
        except Exception:
            self.stop("Не удалось подписаться на события Revit")
            raise

    def stop(self, message="Синхронизация остановлена"):
        self.stop_event.set()
        self.status = message
        for name in reversed(self._subscriptions):
            try:
                if name == "changed":
                    bind_clr_event(self.uiapp.Application, "DocumentChanged", self.changed_handler, False)
                else:
                    bind_clr_event(self.uiapp.Application, "DocumentClosing", self.closing_handler, False)
            except Exception:
                pass
        self._subscriptions = []
        self._events_ready = False
        if self.external_event is not None:
            try:
                self.external_event.Dispose()
            except Exception:
                pass  # Revit may already have disposed it while closing.
            self.external_event = None
        if self.external_handler is not None:
            release_callback(self.external_handler)
            self.external_handler = None
        for root in self._callback_roots:
            release_callback(root)
        self._callback_roots = []

    def request_stop(self, message):
        # Removing a handler inside its own Revit event is prohibited too.
        # Stop networking now and defer listener/CLR cleanup to Execute.
        self.stop_event.set()
        self.status = message
        if self.external_event is not None:
            try:
                self.external_event.Raise()
            except Exception:
                pass  # Revit can already be shutting down; no event edits here.

    def on_changed(self, sender, args):
        if self.stop_event.is_set() or self.applying:
            return
        try:
            if args.GetDocument().Equals(self.doc):
                self.dirty = True
                self.changed_at = time.monotonic()
                self.extra.update(args.GetAddedElementIds())
        except Exception as error:
            self.request_stop(show_error(error))

    def on_closing(self, sender, args):
        if args.Document.Equals(self.doc):
            self.request_stop("Документ Revit закрыт. После открытия запустите граф снова.")

    def network_loop(self):
        # No DB.*, DocumentManager or document access in this thread.
        # ExternalEvent.Raise is the API's permitted cross-thread wake-up only.
        while not self.stop_event.is_set():
            try:
                kind, body = self.jobs.get(timeout=0.25)
            except queue.Empty:
                if not self.results.empty() or (not self.inflight and time.monotonic() >= self.next_poll):
                    self.wake()
                continue
            try:
                if kind == "fetch":
                    result = request_json(self.session + "/live-model")
                else:
                    result = request_json(self.session + "/changes", body)
                self.results.put((kind, result, None))
            except Exception as error:
                self.results.put((kind, None, str(error)))
            self.wake()

    def wake(self):
        event = self.external_event
        if event is not None and not self.stop_event.is_set():
            try:
                event.Raise()
            except Exception:
                pass  # Closing/disposal can race the final background reply.

    def schedule(self, kind, body=None):
        self.jobs.put_nowait((kind, copy.deepcopy(body)))
        self.inflight = True

    def tick(self, uidoc, now):
        if not self.inflight:
            try:
                kind, result, error = self.results.get_nowait()
            except queue.Empty:
                kind = None
        else:
            try:
                kind, result, error = self.results.get_nowait()
                self.inflight = False
            except queue.Empty:
                return
        if kind:
            if error:
                self.status = "Нет подтверждения обмена: {} Повтор через 3 с.".format(error)
                self.next_poll = now + 3.
                # Keep operation_id/outbox after a lost reply; the server deduplicates it.
                return
            if kind == "fetch":
                self.snapshot = result
            else:
                if not isinstance(result, dict) or not result.get("change_id"):
                    raise BridgeError("Сервер не подтвердил изменения.")
                self.waiting_revision = self.outbox["revision"]
                self.outbox = None
                self.status = sync_notice("Изменения доставлены, ожидается подтверждение FEM…", self.checkpoint)
                self.next_poll = now + 0.5
                return
        if self.snapshot is not None:
            response = self.snapshot
            if not isinstance(response, dict) or not isinstance(response.get("revision"), int):
                raise BridgeError("Обновите сервис обмена на сайте: ответ live-model не поддерживается.")
            if response.get("pending"):
                self.status = "Ожидается применение предыдущих изменений в FEM…"
                self.snapshot = None
                self.next_poll = now + 0.5
            elif self.doc.IsReadOnly or self.doc.IsModifiable or now-self.changed_at < 0.35:
                self.status = "Ожидается завершение редактирования Revit…"
                return
            else:
                if self.waiting_revision is not None:
                    if response["revision"] <= self.waiting_revision:
                        if self.direction is not None:
                            self.waiting_revision = None
                            self.last_error = "FEM отклонил изменения: проверьте статус в открытой вкладке FEM."
                            self.status = self.last_error + "\nОбмен ожидает новой правки основной модели."
                            self.failed_revision = response["revision"]
                            self.failed_edit = self.changed_at
                            self.snapshot = None
                            self.next_poll = now + 1.
                            return
                        raise BridgeError("FEM отклонил отправленные изменения. Сверьте модели и запустите синхронизацию снова.")
                    self.waiting_revision = None
                    self.dirty = True
                model = response.get("model")
                if not isinstance(model, dict) or model.get("version") != 1:
                    raise BridgeError("Неподдерживаемая модель FEM.")
                project = model.get("project_id")
                if self.project is not None and self.project != project:
                    raise BridgeError("Код теперь относится к другому проекту FEM. Синхронизация остановлена.")
                self.project = project
                if self.failed_revision == response["revision"] and self.failed_edit == self.changed_at:
                    self.snapshot = None
                    self.next_poll = now + 1.
                    return
                if self.dirty or self.revision != response["revision"]:
                    self.applying = True
                    try:
                        scope = stable_scope(self.site, model)
                        if self.checkpoint is None:
                            self.checkpoint = load_checkpoint(scope, str(self.doc.ProjectInformation.UniqueId))
                        if self.direction == "fem2revit":
                            scope, count = apply_live_model(self.doc, model, self.site, self.checkpoint, authority=self.direction)
                            local = fem_binding_ack(model, self.checkpoint, str(self.doc.ProjectInformation.UniqueId))
                        elif self.direction == "revit2fem":
                            bind_revit_master(self.doc, model, self.site, self.checkpoint)
                            local = collect_revit_master(self.doc, uidoc, model, self.site, self.checkpoint)
                        else:
                            scope, count = apply_live_model(self.doc, model, self.site, self.checkpoint)
                            extra = [self.doc.GetElement(id_) for id_ in self.extra]
                            local, warnings = collect_revit_model(self.doc, uidoc, model, scope,
                                                                 [e for e in extra if e is not None], False)
                            if warnings:
                                raise BridgeError(report("Не все элементы прочитаны; автоматическая отправка остановлена.", warnings))
                        save_checkpoint(self.checkpoint)
                        self.failed_revision = None
                        self.last_error = None
                    except Exception as error:
                        if self.direction is None:
                            raise
                        self.last_error = show_error(error)
                        self.status = self.last_error + "\nОбмен не завершён: ожидается исправление модели или новая ревизия."
                        self.failed_revision = response["revision"]
                        self.failed_edit = self.changed_at
                        self.snapshot = None
                        self.next_poll = now + 1.
                        return
                    finally:
                        self.applying = False
                    self.dirty = False
                    self.revision = response["revision"]
                    if not models_equal(model, local):
                        self.outbox = {"revision": response["revision"], "model": local,
                                       "operation_id": uuid.uuid4().hex}
                        self.status = sync_notice("{}: подготовлены изменения.".format(self.direction or "Обмен"),self.checkpoint)
                    else:
                        self.extra.clear()
                        self.status = sync_notice("Модели синхронизированы · ревизия {} · {}".format(self.revision,self.direction or "обмен"), self.checkpoint)
                        if not self.realtime:
                            self.stop(self.status)
                            return
                self.snapshot = None
                self.next_poll = now + 1.
        if self.inflight or now < self.next_poll:
            return
        self.schedule("post", self.outbox) if self.outbox else self.schedule("fetch")

    def on_external(self, sender, args):
        if self.stop_event.is_set():
            self.stop(self.status)
            return
        now = time.monotonic()
        # Never drop a network completion wake-up: the worker remains inflight
        # until Execute consumes that result, even when replies arrive <100ms.
        try:
            self.attach_document_events()
            if not self.rearmed:
                self.rearmed = True
                # Manual Dynamo can cache a Python node with unchanged inputs.
                # Mark ONLY this node dirty after the run, never execute a graph here.
                try:
                    clr.AddReference("DynamoRevitDS")
                    from Dynamo.Applications import DynamoRevit
                    workspace = DynamoRevit.RevitDynamoModel.CurrentWorkspace
                    if str(workspace.RunSettings.RunType) == "Manual":
                        for node in workspace.Nodes:
                            if node.GUID.ToString("N") == globals().get("FEM_SYNC_NODE_ID"):
                                node.OnNodeModified(True)
                except Exception:
                    pass  # Player normally forces a run itself; this is a cache fallback.
            if not self.doc.IsValidObject:
                self.stop("Документ Revit закрыт")
                return
            uidoc = sender.ActiveUIDocument
            if uidoc is None or not uidoc.Document.Equals(self.doc):
                self.status = "Пауза: активен другой документ Revit"
                return
            self.tick(uidoc, now)
        except Exception as error:
            self.last_error = show_error(error)
            self.stop(self.last_error)


def synchronize_models(code, realtime, revit_primary=False, site=FEM_SITE):
    registry = sys.modules.setdefault(_REGISTRY, types.ModuleType(_REGISTRY))
    code = str(code or "").strip()
    direction = sync_direction(revit_primary)
    previous = getattr(registry, "controller", None)
    previous_status = previous.status if previous is not None else ""
    if (previous is not None and realtime and previous.realtime and
            getattr(previous, "build", None) == globals().get("FEM_SYNC_BUILD", "development") and
            previous.direction == direction and
            previous.site == site and previous.code == code and not previous.stop_event.is_set()):
        doc, _ = active_document()
        if previous.doc.IsValidObject and previous.doc.Equals(doc):
            # Automatic Dynamo reruns may follow our own Revit transactions.
            # Reuse the live controller, preserving queues and acknowledgements.
            return "Синхронизация уже работает.\n{}\nDynamo можно оставить в ручном режиме; realtime выполняет обмен самостоятельно.".format(previous.status)
    if previous is not None and previous.direction != direction and not previous.stop_event.is_set() and (previous.outbox or previous.waiting_revision is not None):
        return "Дождитесь подтверждения предыдущего обмена перед сменой направления.\n{}".format(previous.status)
    if previous is not None:
        previous.stop()
    controller = LiveController(site, code, realtime, direction)
    registry.controller = controller  # Strong root for the controller and .NET delegates.
    controller.start()
    return ("Синхронизация моделей запущена: " + direction + ".\n{}\n"
            "Соединение работает после завершения графа. Для остановки снимите realtime и нажмите ▶.\n"
            "Сохраните проект FEM и документ Revit: постоянные связи хранятся в них.{}".format(
                "Realtime включён" if realtime else "Разовая синхронизация, затем остановка",
                "\nПредыдущий статус: " + previous_status if previous_status else ""))
