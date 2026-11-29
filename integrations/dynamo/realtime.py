"""Experimental CPython3 controller. Revit API is used ONLY on Idling callbacks."""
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
    # CPython/Python.NET versions differ in Python interface implementation.
    # A cached, tiny in-memory CLR adapter avoids installing/loading an add-in DLL.
    clr.AddReference("RevitAPIUI")
    from Autodesk.Revit import UI
    from System import Action, Activator, Type, Void
    from System.Reflection import AssemblyName, TypeAttributes, MethodAttributes, FieldAttributes
    from System.Reflection.Emit import AssemblyBuilder, AssemblyBuilderAccess, OpCodes
    registry = sys.modules.setdefault(_REGISTRY, types.ModuleType(_REGISTRY))
    handler_type = getattr(registry, "handler_type", None)
    action_type = clr.GetClrType(Action[UI.UIApplication])
    interface = clr.GetClrType(UI.IExternalEventHandler)
    if handler_type is None:
        assembly = AssemblyBuilder.DefineDynamicAssembly(AssemblyName("RconcreteDynamoCallback"), AssemblyBuilderAccess.Run)
        module = assembly.DefineDynamicModule("Callback")
        builder = module.DefineType("RconcreteDynamoCallback.Handler", TypeAttributes.Public | TypeAttributes.Class)
        builder.AddInterfaceImplementation(interface)
        builder.DefineDefaultConstructor(MethodAttributes.Public)
        field = builder.DefineField("Callback", action_type, FieldAttributes.Public)
        execute = builder.DefineMethod("Execute", MethodAttributes.Public | MethodAttributes.Virtual,
                                       clr.GetClrType(Void), Array[Type]([clr.GetClrType(UI.UIApplication)]))
        il = execute.GetILGenerator()
        il.Emit(OpCodes.Ldarg_0); il.Emit(OpCodes.Ldfld, field); il.Emit(OpCodes.Ldarg_1)
        il.Emit(OpCodes.Callvirt, action_type.GetMethod("Invoke")); il.Emit(OpCodes.Ret)
        builder.DefineMethodOverride(execute, interface.GetMethod("Execute"))
        name = builder.DefineMethod("GetName", MethodAttributes.Public | MethodAttributes.Virtual,
                                   clr.GetClrType(String), Array[Type]([]))
        il = name.GetILGenerator(); il.Emit(OpCodes.Ldstr, "Rconcrete FEM Dynamo sync"); il.Emit(OpCodes.Ret)
        builder.DefineMethodOverride(name, interface.GetMethod("GetName"))
        handler_type = builder.CreateType()
        registry.handler_type = handler_type
    handler = Activator.CreateInstance(handler_type)
    handler_type.GetField("Callback").SetValue(handler, Action[UI.UIApplication](lambda app: callback(app, None)))
    return UI.ExternalEvent.Create(handler), handler


class LiveController:
    def __init__(self, site, code, realtime):
        self.site, self.code = site, code
        self.session, _ = open_session(site, code)
        self.doc, uidoc = active_document()
        self.uiapp = DocumentManager.Instance.CurrentUIApplication
        self.realtime = bool(realtime)
        self.stop_event = threading.Event()
        self.jobs, self.results = queue.Queue(maxsize=1), queue.Queue()
        self.inflight = False
        self.snapshot = None
        self.outbox = None
        self.waiting_revision = None
        self.next_poll = 0.
        self.last_tick = 0.
        self.changed_at = 0.
        self.dirty = True
        self.applying = False
        self.extra = set(uidoc.Selection.GetElementIds())
        self.revision = None
        self.project = None
        self.checkpoint = None
        self.status = "Подключение к FEM…"
        self.last_error = None
        self.rearmed = False
        self._subscriptions = []
        self.external_event = None
        self.external_handler = None
        self.worker = threading.Thread(target=self.network_loop, name="FEM Dynamo exchange", daemon=True)

    def start(self):
        from System import EventHandler
        from Autodesk.Revit.UI.Events import IdlingEventArgs
        from Autodesk.Revit.DB.Events import DocumentChangedEventArgs, DocumentClosingEventArgs
        self.idling_handler = EventHandler[IdlingEventArgs](self.on_idling)
        self.changed_handler = EventHandler[DocumentChangedEventArgs](self.on_changed)
        self.closing_handler = EventHandler[DocumentClosingEventArgs](self.on_closing)
        try:
            self.external_event, self.external_handler = external_wakeup(self.on_idling)
            self.uiapp.Idling += self.idling_handler
            self._subscriptions.append("idle")
            self.uiapp.Application.DocumentChanged += self.changed_handler
            self._subscriptions.append("changed")
            self.uiapp.Application.DocumentClosing += self.closing_handler
            self._subscriptions.append("closing")
            self.worker.start()
        except Exception:
            self.stop("Не удалось подписаться на события Revit")
            raise

    def stop(self, message="Синхронизация остановлена"):
        self.stop_event.set()
        self.status = message
        for name in reversed(self._subscriptions):
            try:
                if name == "idle":
                    self.uiapp.Idling -= self.idling_handler
                elif name == "changed":
                    self.uiapp.Application.DocumentChanged -= self.changed_handler
                else:
                    self.uiapp.Application.DocumentClosing -= self.closing_handler
            except Exception:
                pass
        self._subscriptions = []
        if self.external_event is not None:
            try:
                self.external_event.Dispose()
            finally:
                self.external_event = None
                if self.external_handler is not None:
                    self.external_handler.GetType().GetField("Callback").SetValue(self.external_handler, None)
                self.external_handler = None

    def on_changed(self, sender, args):
        if self.stop_event.is_set() or self.applying:
            return
        try:
            if args.GetDocument().Equals(self.doc):
                self.dirty = True
                self.changed_at = time.monotonic()
                self.extra.update(args.GetAddedElementIds())
        except Exception as error:
            self.stop(show_error(error))

    def on_closing(self, sender, args):
        if args.Document.Equals(self.doc):
            self.stop("Документ Revit закрыт. После открытия запустите граф снова.")

    def network_loop(self):
        # No DB.*, DocumentManager or document access in this thread.
        # ExternalEvent.Raise is the API's permitted cross-thread wake-up only.
        while not self.stop_event.is_set():
            try:
                kind, body = self.jobs.get(timeout=0.25)
            except queue.Empty:
                if not self.inflight and time.monotonic() >= self.next_poll:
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
                self.status = "Изменения Revit доставлены, ожидается подтверждение FEM…"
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
                if self.dirty or self.revision != response["revision"]:
                    self.applying = True
                    try:
                        scope = stable_scope(self.site, model)
                        if self.checkpoint is None:
                            self.checkpoint = load_checkpoint(scope, str(self.doc.ProjectInformation.UniqueId))
                        scope, count = apply_live_model(self.doc, model, self.site, self.checkpoint)
                        save_checkpoint(self.checkpoint)
                        extra = [self.doc.GetElement(id_) for id_ in self.extra]
                        local, warnings = collect_revit_model(self.doc, uidoc, model, scope,
                                                             [e for e in extra if e is not None], False)
                        if warnings:
                            raise BridgeError(report("Не все элементы прочитаны; автоматическая отправка остановлена.", warnings))
                    finally:
                        self.applying = False
                    self.dirty = False
                    self.revision = response["revision"]
                    if not models_equal(model, local):
                        self.outbox = {"revision": response["revision"], "model": local,
                                       "operation_id": uuid.uuid4().hex}
                    else:
                        self.extra.clear()
                        self.status = "Модели синхронизированы · ревизия {}".format(self.revision)
                        if not self.realtime:
                            self.stop(self.status)
                            return
                self.snapshot = None
                self.next_poll = now + 1.
        if self.inflight or now < self.next_poll:
            return
        self.schedule("post", self.outbox) if self.outbox else self.schedule("fetch")

    def on_idling(self, sender, args):
        if self.stop_event.is_set():
            return
        now = time.monotonic()
        if now-self.last_tick < 0.1:
            return
        self.last_tick = now
        try:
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


def synchronize_models(code, realtime, site=FEM_SITE):
    registry = sys.modules.setdefault(_REGISTRY, types.ModuleType(_REGISTRY))
    previous = getattr(registry, "controller", None)
    previous_status = previous.status if previous is not None else ""
    if previous is not None:
        previous.stop()
    controller = LiveController(site, str(code or "").strip(), realtime)
    registry.controller = controller  # Strong root for the controller and .NET delegates.
    controller.start()
    return ("Синхронизация моделей запущена.\n{}\n"
            "Соединение работает после завершения графа. Для остановки снимите realtime и нажмите ▶.\n"
            "Сохраните проект FEM и документ Revit: постоянные связи хранятся в них.{}".format(
                "Realtime включён" if realtime else "Разовая синхронизация, затем остановка",
                "\nПредыдущий статус: " + previous_status if previous_status else ""))
