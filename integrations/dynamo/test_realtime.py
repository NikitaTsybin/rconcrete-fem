"""Offline protocol/lifecycle tests. No Autodesk runtime is simulated as a real Revit."""
import copy
import ast
import hashlib
import json
import queue
import sys
import threading
import time
import types
import unittest
import uuid
import tempfile
from unittest.mock import patch
from contextlib import contextmanager
from pathlib import Path
from types import SimpleNamespace as NS

ROOT = Path(__file__).resolve().parent


class BridgeError(Exception):
    pass


def namespace():
    ns = {"BridgeError": BridgeError}
    for filename in ("revit_to_fem.py", "sync_core.py", "clr_callbacks.py", "floor_sketch.py", "directional.py", "realtime.py"):
        exec(compile((ROOT/filename).read_text(encoding="utf-8"), filename, "exec"), ns)
    return ns


def model():
    return dict(version=1, project_id="a"*32, document_id="doc-1", levels=[],
                slabs=[], walls=[dict(id="1", revit_id="uid-1", level_id="1",
                points=[[0., 0.], [4000., 0.]], bottom_z_mm=0., top_z_mm=3000., thickness_mm=200.)],
                holes=[], beams=[], columns=[])


class Reconcile(unittest.TestCase):
    def test_player_has_only_code_and_realtime_inputs_and_a_result(self):
        import build_graphs
        graph=build_graphs.build("Revit_FEM_Sync", "FEM_SYNC_NODE_ID='__FEM_SYNC_NODE_ID__'", "Синхронизировать модели",live=True)
        self.assertEqual([i["Type2"] for i in graph["Inputs"]],["string","boolean","boolean"])
        self.assertEqual([i["Name"] for i in graph["Inputs"]],["Код обмена","Синхронизация в реальном времени","Revit2FEM (True) / FEM2Revit (False)"])
        self.assertEqual(len([n for n in graph["View"]["NodeViews"] if n["IsSetAsInput"]]),3)
        self.assertEqual(graph["View"]["Dynamo"]["RunType"],"Manual")
        self.assertEqual(len(graph["Outputs"]),1)
        python=next(n for n in graph["Nodes"] if n["NodeType"]=="PythonScriptNode")
        self.assertIn(python["Id"],python["Code"])
    def test_session_code_does_not_change_the_binding_scope(self):
        ns = namespace()
        a, b = model(), model()
        b["session_code"] = "new-code-after-restart"
        self.assertEqual(ns["stable_scope"]("https://fem.rconcrete.ru/", a),
                         ns["stable_scope"]("https://fem.rconcrete.ru", b))
        b["project_id"] = "b"*32
        self.assertNotEqual(ns["stable_scope"]("https://fem.rconcrete.ru", a),
                            ns["stable_scope"]("https://fem.rconcrete.ru", b))
        with self.assertRaises(BridgeError):
            ns["stable_scope"]("https://fem.rconcrete.ru", {})

    def test_offline_changes_conflicts_and_replayed_geometry(self):
        ns = namespace()
        base = model()["walls"][0]
        local, remote = copy.deepcopy(base), copy.deepcopy(base)
        local["points"][0][0] = 100.
        remote["points"][0][0] = 200.
        rule = ns["reconciliation"]
        self.assertEqual(rule("walls", base, local, base), "local")
        self.assertEqual(rule("walls", base, base, remote), "remote")
        self.assertEqual(rule("walls", base, local, remote), "conflict")
        self.assertEqual(rule("walls", base, remote, remote), "same")
        self.assertEqual(rule("walls", None, local, base), "local")

    def test_binding_acknowledgement_is_sent_even_without_a_geometry_edit(self):
        ns = namespace()
        a, b = model(), model()
        a["document_id"] = None
        a["walls"][0].pop("revit_id")
        self.assertFalse(ns["models_equal"](a,b))
        self.assertTrue(ns["models_equal"](b,copy.deepcopy(b)))

    def test_cyclic_floor_vertices_and_small_rounding_noise_do_not_echo(self):
        ns = namespace()
        a=dict(level_id="1", z_mm=0., thickness_mm=200., points=[[0.,0.],[1000.,0.],[1000.,1000.]])
        b=copy.deepcopy(a);b["points"]=list(reversed(b["points"][1:]+b["points"][:1]))
        b["z_mm"]+=1e-7
        self.assertTrue(ns["geometry_equal"]("slabs", a,b))
        b["z_mm"]+=1.
        self.assertFalse(ns["geometry_equal"]("slabs", a,b))

    def test_translation_recognizes_rotated_and_reversed_vertex_order(self):
        ns=namespace()
        before=[[0.,0.],[10.,0.],[10.,10.],[0.,10.]]
        after=[[x+20.,y-5.] for x,y in before]
        after=list(reversed(after[2:]+after[:2]))
        self.assertEqual(ns["profile_translation"](before,after),[20.,-5.])
        after[0][0]+=1.
        self.assertIsNone(ns["profile_translation"](before,after))

    def test_real_levels_keep_stored_floor_mapping_when_revit_elevation_differs(self):
        ns=namespace()
        class Level:pass
        level=Level();level.UniqueId="revit-level";level.ProjectElevation=2500.
        ns.update(DB=NS(Level=Level),mm=lambda x:x,LEVEL_TOLERANCE_MM=.5,MIN_FEM_FLOOR_SPACING_MM=100.)
        levels=ns["Levels"]([dict(id="floor-A",name="Этаж А",z_mm=3000.,top_mm=6000.)],
            [("slab-1",object(),dict(level_uid="revit-level",level_id="floor-A"))])
        self.assertEqual(levels.id_for(level),"floor-A")
        self.assertEqual(levels.new,{})

    def test_wrong_document_stops_before_any_object_creation(self):
        ns=namespace()
        ns["get_schema"] = lambda **kw: self.fail("must reject before touching model")
        with self.assertRaisesRegex(BridgeError,"другим документом"):
            ns["apply_live_model"](NS(ProjectInformation=NS(UniqueId="other-doc")),model(),"https://fem.rconcrete.ru")

    def test_restart_checkpoint_preserves_links_and_undo_baseline(self):
        ns=namespace()
        with tempfile.TemporaryDirectory() as folder:
            path=Path(folder)/"state.json"
            ns["checkpoint_path"]=lambda scope,doc:path
            value=ns["load_checkpoint"]("scope","doc")
            value["known"]={"walls":{"1":"unchanged-unique-id"}}
            current=model()["walls"][0]
            value["records"]={"walls":{"1":current}}
            ns["save_checkpoint"](value)
            # A fresh controller loads the same binding and a baseline outside Revit Undo.
            restored=ns["load_checkpoint"]("scope","doc")
            self.assertEqual(restored,value)
            undo=copy.deepcopy(current);undo["points"][0][0]=-100.
            self.assertEqual(ns["reconciliation"]("walls",restored["records"]["walls"]["1"],undo,current),"local")
            self.assertEqual(list(Path(folder).iterdir()),[path])


class Controller(unittest.TestCase):
    def make(self, realtime=True):
        ns=namespace()
        doc=NS(ProjectInformation=NS(UniqueId="doc-1"), IsReadOnly=False,IsModifiable=False,IsValidObject=True)
        uidoc=NS(Document=doc,Selection=NS(GetElementIds=lambda: []))
        ns.update(open_session=lambda site,code: ("session", "scope"),
                  active_document=lambda: (doc,uidoc),
                  DocumentManager=NS(Instance=NS(CurrentUIApplication=NS())), show_error=str,
                  load_checkpoint=lambda scope,doc:{"scope":scope,"document_id":doc,"known":{},"records":{}},
                  save_checkpoint=lambda value:None)
        controller=ns["LiveController"]("https://fem.rconcrete.ru","code",realtime)
        return ns,controller,uidoc

    def test_lost_post_reply_retries_the_same_operation(self):
        ns,c,u=self.make()
        c.outbox={"revision":4,"model":model(),"operation_id":"one-operation"}
        c.inflight=True
        c.results.put(("post",None,"connection lost"))
        c.tick(u,10.)
        self.assertEqual(c.outbox["operation_id"],"one-operation")
        c.tick(u,14.)
        kind,body=c.jobs.get_nowait()
        self.assertEqual(kind,"post")
        self.assertEqual(body,c.outbox)
        self.assertIsNot(body,c.outbox)

    def test_direction_selects_one_writer_and_error_recovers_on_new_revision(self):
        for direction in ("fem2revit","revit2fem"):
            ns,c,u=self.make();c.direction=direction
            ns["collect_revit_model"]=lambda *args:self.fail("legacy two-way path must not execute")
            calls=[]
            def apply(*args,**kwargs):
                calls.append(("apply",kwargs.get("authority")))
                if len(calls)==1:raise TypeError("Ошибка API плиты")
                return "scope",0
            def bind(*args):
                calls.append(("bind",))
                if len(calls)==1:raise BridgeError("Закреплена плита")
            ns.update(apply_live_model=apply,bind_revit_master=bind,
                      collect_revit_master=lambda *args:model())
            def reply(rev,now):
                c.inflight=True;c.results.put(("fetch",dict(revision=rev,pending=False,model=model()),None));c.tick(u,now)
            reply(1,10.)
            self.assertFalse(c.stop_event.is_set())
            self.assertIn("ожидается",c.status)
            reply(1,12.);self.assertEqual(len(calls),1)
            reply(2,14.);self.assertEqual(len(calls),2)
            self.assertIsNone(c.last_error)
            self.assertFalse(c.stop_event.is_set())
            self.assertTrue(all(x[0]==("apply" if direction=="fem2revit" else "bind") for x in calls))

    def test_rejected_change_keeps_polling_and_waits_for_master_edit(self):
        ns,c,u=self.make();c.direction="revit2fem";c.waiting_revision=4
        c.inflight=True;c.results.put(("fetch",dict(revision=4,pending=False,model=model()),None))
        c.tick(u,10.)
        self.assertFalse(c.stop_event.is_set());self.assertIsNone(c.waiting_revision)
        self.assertIn("отклонил",c.status);self.assertEqual(c.failed_revision,4)
        c.tick(u,12.)
        self.assertEqual(c.jobs.get_nowait(),("fetch",None))

    def test_pending_server_change_waits_without_touching_revit(self):
        ns,c,u=self.make()
        ns["apply_live_model"]=lambda *args:self.fail("pending snapshot must not be applied")
        c.inflight=True
        c.results.put(("fetch",{"revision":1,"pending":True,"model":model()},None))
        c.tick(u,10.)
        self.assertIsNone(c.snapshot)
        self.assertFalse(c.inflight)
        self.assertIn("предыдущих",c.status)

    def test_one_shot_finishes_and_does_not_recreate_on_unchanged_ack(self):
        ns,c,u=self.make(False)
        calls=[]
        ns["apply_live_model"]=lambda *args:calls.append("apply") or ("scope",0)
        ns["collect_revit_model"]=lambda *args:(model(),[])
        c.inflight=True
        c.results.put(("fetch",{"revision":2,"pending":False,"model":model()},None))
        c.tick(u,10.)
        self.assertTrue(c.stop_event.is_set())
        self.assertEqual(calls,["apply"])
        self.assertTrue(c.jobs.empty())

    def test_rejected_post_is_not_silently_replayed_forever(self):
        ns,c,u=self.make()
        c.waiting_revision=4
        c.inflight=True
        c.results.put(("fetch",{"revision":4,"pending":False,"model":model()},None))
        with self.assertRaisesRegex(BridgeError,"отклонил"):
            c.tick(u,10.)

    def test_network_worker_does_not_enter_revit_api(self):
        ns,c,u=self.make()
        main=threading.get_ident()
        seen=[]
        ns["request_json"]=lambda *args:seen.append(threading.get_ident()) or {"revision":1,"model":model()}
        c.worker.start()
        c.schedule("fetch")
        result=c.results.get(timeout=2.)
        c.stop_event.set();c.worker.join(timeout=2.)
        self.assertEqual(result[0],"fetch")
        self.assertTrue(seen and all(id_!=main for id_ in seen))

    def test_stop_unsubscribes_each_delegate_only_once(self):
        ns,c,u=self.make()
        class Event:
            def __init__(self):self.items=["handler"]
            def __isub__(self,x):self.items.remove(x);return self
        c.changed_handler=c.closing_handler="handler"
        events=[Event(),Event()]
        c.uiapp=NS(Application=NS(DocumentChanged=events[0],DocumentClosing=events[1]))
        def bind(target,name,handler,add=True):
            self.assertFalse(add)
            getattr(target,name).__isub__(handler)
        ns["bind_clr_event"]=bind
        c._subscriptions=["changed","closing"]
        c.stop();c.stop()
        self.assertTrue(c.stop_event.is_set())
        self.assertTrue(all(not e.items for e in events))

    def test_automatic_reruns_reuse_live_controller_and_changed_input_restarts(self):
        ns=namespace()
        name="_rconcrete_fem_test_registry_"+uuid.uuid4().hex
        ns["_REGISTRY"]=name
        order=[]
        doc=NS(IsValidObject=True)
        doc.Equals=lambda other:other is doc
        ns["active_document"]=lambda:(doc,None)
        class Fake:
            def __init__(self,site,code,realtime,direction):
                self.status="current status"
                self.build=ns.get("FEM_SYNC_BUILD","development")
                self.site,self.code,self.realtime,self.doc=site,code,realtime,doc
                self.direction=direction;self.outbox=None;self.waiting_revision=None
                self.stop_event=threading.Event()
            def start(self):order.append("start")
            def stop(self):order.append("stop")
        ns["LiveController"]=Fake
        try:
            ns["synchronize_models"]("code",True)
            self.assertIn("current status",ns["synchronize_models"]("code",True))
            self.assertEqual(order,["start"])
            ns["synchronize_models"]("code-2",True)
            self.assertEqual(order,["start","stop","start"])
            ns["synchronize_models"]("code-2",False)
            self.assertEqual(order,["start","stop","start","stop","start"])
            ns["synchronize_models"]("code-2",True)
            ns["FEM_SYNC_BUILD"]="updated-graph"
            ns["synchronize_models"]("code-2",True)
            self.assertEqual(order,["start","stop","start","stop","start","stop","start","stop","start"])
            current=sys.modules[name].controller
            current.outbox={"operation_id":"awaiting-ack"}
            self.assertIn("Дождитесь",ns["synchronize_models"]("code-2",True,True))
            self.assertIs(sys.modules[name].controller,current)
            current.outbox=None
            ns["synchronize_models"]("code-2",True,True)
            self.assertEqual(sys.modules[name].controller.direction,"revit2fem")
        finally:sys.modules.pop(name,None)

    def test_start_failure_releases_all_created_callbacks_and_subscriptions(self):
        ns,c,u=self.make()
        class Event:
            def __init__(self):self.items=[]
            def __iadd__(self,x):self.items.append(x);return self
            def __isub__(self,x):self.items.remove(x);return self
        class Handler:
            @classmethod
            def __class_getitem__(cls,args):return args
        modules={name:types.ModuleType(name) for name in (
            "System","Autodesk","Autodesk.Revit","Autodesk.Revit.UI",
            "Autodesk.Revit.UI.Events","Autodesk.Revit.DB","Autodesk.Revit.DB.Events")}
        modules["System"].EventHandler=Handler
        modules["Autodesk.Revit.UI.Events"].IdlingEventArgs=object
        modules["Autodesk.Revit.DB.Events"].DocumentChangedEventArgs=object
        modules["Autodesk.Revit.DB.Events"].DocumentClosingEventArgs=object
        roots=[];released=[]
        def event_callback(*args):
            root=object();roots.append(root);return object(),root
        external=object()
        def dispose():raise RuntimeError("already disposed")
        events=[Event(),Event(),Event()]
        c.uiapp=NS(Idling=events[0],Application=NS(DocumentChanged=events[1],DocumentClosing=events[2]))
        ns.update(event_callback=event_callback,release_callback=released.append,
                  external_wakeup=lambda callback:(NS(Dispose=dispose),external))
        def bind(target,name,handler,add=True):
            event=getattr(target,name)
            event.__iadd__(handler) if add else event.__isub__(handler)
        ns["bind_clr_event"]=bind
        def fail():raise RuntimeError("worker failed to start")
        c.worker=NS(start=fail)
        with patch.dict(sys.modules,modules):
            with self.assertRaisesRegex(RuntimeError,"worker failed"):
                c.start()
        self.assertTrue(all(not event.items for event in events))
        self.assertEqual(released,[external]+roots)
        self.assertEqual(c._callback_roots,[])
        self.assertIsNone(c.external_event)
        self.assertIsNone(c.external_handler)
        c.stop()
        self.assertEqual(released,[external]+roots)

    def test_start_inside_idling_defers_document_events_to_external_execute(self):
        ns,c,u=self.make()
        c.doc.Equals=lambda other:other is c.doc
        c.uiapp=NS(Application=NS(),ActiveUIDocument=u)
        c.rearmed=True
        phase=["Dynamo/Idling"]
        calls=[];released=[];roots=[]
        class Handler:
            @classmethod
            def __class_getitem__(cls,args):return args
        modules={name:types.ModuleType(name) for name in (
            "System","Autodesk","Autodesk.Revit","Autodesk.Revit.DB","Autodesk.Revit.DB.Events")}
        modules["System"].EventHandler=Handler
        modules["Autodesk.Revit.DB.Events"].DocumentChangedEventArgs=object
        modules["Autodesk.Revit.DB.Events"].DocumentClosingEventArgs=object
        def bind(target,name,delegate,add=True):
            self.assertEqual(phase[0],"ExternalEvent.Execute")
            self.assertNotEqual(name,"Idling")
            calls.append((name,add))
        def create(callback,typ):
            root=object();roots.append(root);return object(),root
        external=object()
        ns.update(bind_clr_event=bind,event_callback=create,release_callback=released.append,
            external_wakeup=lambda callback:(NS(Raise=lambda:calls.append("raise"),Dispose=lambda:calls.append("dispose")),external))
        c.worker=NS(start=lambda:calls.append("start"))
        c.tick=lambda *args:calls.append("tick")
        with patch.dict(sys.modules,modules):
            c.start()
            self.assertEqual(calls,["start","raise"])
            self.assertEqual(roots,[])
            phase[0]="ExternalEvent.Execute"
            c.on_external(c.uiapp,None)
            c.on_external(c.uiapp,None)
        self.assertEqual([x for x in calls if isinstance(x,tuple)],[("DocumentChanged",True),("DocumentClosing",True)])
        self.assertEqual(calls.count("tick"),2)
        c.stop()
        self.assertEqual(released,[external]+roots)

    def test_document_closing_defers_unsubscribe_until_external_execute(self):
        ns,c,u=self.make()
        c.doc.Equals=lambda other:other is c.doc
        c.uiapp.Application=NS()
        c.closing_handler="delegate"
        c._subscriptions=["closing"]
        released=[];unbound=[];raised=[]
        root=object();external=object()
        c._callback_roots=[root]
        c.external_handler=external
        c.external_event=NS(Raise=lambda:raised.append(True),Dispose=lambda:None)
        ns.update(bind_clr_event=lambda *args:unbound.append(args),release_callback=released.append)
        c.on_closing(None,NS(Document=c.doc))
        self.assertTrue(c.stop_event.is_set())
        self.assertEqual(raised,[True])
        self.assertEqual(unbound,[])
        self.assertEqual(released,[])
        c.on_external(c.uiapp,None)
        self.assertEqual(len(unbound),1)
        self.assertEqual(unbound[0][1:],("DocumentClosing","delegate",False))
        self.assertEqual(released,[external,root])
        self.assertEqual(c._callback_roots,[])
        self.assertIsNone(c.external_event)
        self.assertIsNone(c.external_handler)
        c.stop()
        self.assertEqual(released,[external,root])

    def test_fast_external_callbacks_do_not_drop_network_completion(self):
        ns,c,u=self.make()
        c.doc.Equals=lambda other:other is c.doc
        c.uiapp=NS(ActiveUIDocument=u)
        c.rearmed=True
        c.attach_document_events=lambda:None
        calls=[];now=[100.]
        ns["time"]=NS(monotonic=lambda:now[0])
        c.tick=lambda *args:calls.append(args)
        c.on_external(c.uiapp,None)
        now[0]+=.001
        c.on_external(c.uiapp,None)
        self.assertEqual(len(calls),2)

    def test_unconsumed_reply_keeps_waking_after_other_document_pause(self):
        ns,c,u=self.make()
        ready=threading.Event()
        c.external_event=NS(Raise=ready.set)
        c.inflight=True
        c.results.put(("fetch",{"revision":1,"model":model()},None))
        c.worker.start()
        try:
            self.assertTrue(ready.wait(2.),"queued reply lost its foreground wake-up")
            self.assertFalse(c.results.empty())
        finally:
            c.stop_event.set();c.worker.join(timeout=2.)


class UpsertLifecycle(unittest.TestCase):
    def setUp(self):
        self.ns=namespace()
        class Element:pass
        class Wall(Element):pass
        class Floor(Element):pass
        class Opening(Element):pass
        class Family(Element):pass
        class Level(Element):pass
        self.Wall=Wall
        self.elements={}
        self.registries={}
        self.created=[]
        self.doc=NS(ProjectInformation=NS(UniqueId="doc-1"), Application=NS(ShortCurveTolerance=0.001),
                    GetElement=lambda uid:self.elements.get(uid))
        level=Level();level.ProjectElevation=0.;level.Id="level";level.UniqueId="level-uid"
        self.level=level
        class Collection(list):
            def WherePasses(self,*args):return self
        def collect(doc,cls):return Collection([level] if cls is Level else [e for e in self.elements.values() if isinstance(e,cls)])
        def scoped(doc,cls,schema,scope,kind):
            return {e.record["id"]:(e,e.link) for e in collect(doc,cls)
                    if getattr(e,"link",None) and e.link["scope"]==scope and e.link["kind"]==kind}
        tree=ast.parse((ROOT/"common.py").read_text(encoding="utf-8"))
        node=next(n for n in tree.body if isinstance(n,ast.FunctionDef) and n.name=="by_model_id")
        exec(compile(ast.Module(body=[node],type_ignores=[]),"common.py","exec"),self.ns)
        def mark(e,schema,scope,kind,record,level=None):
            e.link=dict(scope=scope,kind=kind,baseline=copy.deepcopy(record))
        def create(doc,level,r,short):
            e=Wall();e.UniqueId="created-"+str(len(self.created));e.record=copy.deepcopy(r)
            self.created.append(e.UniqueId);self.elements[e.UniqueId]=e;return e
        def create_floor(doc,level,r,short):
            e=Floor();e.UniqueId="floor-"+str(len(self.created));e.record=copy.deepcopy(r)
            self.created.append(e.UniqueId);self.elements[e.UniqueId]=e;return e
        @contextmanager
        def group(*args):yield NS(Assimilate=lambda:"committed")
        self.ns.update(DB=NS(Floor=Floor,Wall=Wall,Opening=Opening,FamilyInstance=Family,Level=Level,
                            TransactionGroup=lambda *args:None,TransactionStatus=NS(Committed="committed")),
            ES=NS(ExtensibleStorageFilter=lambda *args:None), SCHEMA_ID="schema",
            get_schema=lambda **kwargs:"schema", scoped_elements=scoped, collect=collect,
            registry_read=lambda doc:copy.deepcopy(self.registries),
            registry_write=lambda doc,scope,r:self.registries.update({scope:copy.deepcopy(r)}),
            live_mark=mark,read_mark=lambda e,*args:getattr(e,"link",None),
            any_mark=lambda e,*args:getattr(e,"link",None),
            live_read=lambda doc,e,*args:dict(copy.deepcopy(e.record),revit_id=e.UniqueId),
            update_live_element=lambda doc,e,kind,before,after,*args:setattr(e,"record",copy.deepcopy(after)),
            create_wall=create,create_floor=create_floor,create_opening=create,create_beam=create,create_column=create,
            same_outline=lambda a,b:self.ns["geometry_equal"]("holes",dict(slab_id="1",points=a),dict(slab_id="1",points=b)),
            update_floor_profile=lambda doc,e,before,after,*args:setattr(e,"record",copy.deepcopy(after)),
            mm=lambda value:value,LEVEL_TOLERANCE_MM=.5,transaction_scope=group,run_transaction=lambda doc,fn:fn())
        self.remote=model();self.remote["document_id"]=None;self.remote["walls"][0].pop("revit_id")
        self.remote["levels"]=[dict(id="1",z_mm=0.)]
        self.cp=dict(scope=self.ns["stable_scope"]("https://fem.rconcrete.ru",self.remote),
                     document_id="doc-1",known={},records={})

    def apply(self, authority=None):
        return self.ns["apply_live_model"](self.doc,self.remote,"https://fem.rconcrete.ru",self.cp,authority)

    def test_retry_reopen_and_lost_marks_never_create_a_second_wall(self):
        self.assertEqual(self.apply()[1],1)
        original=list(self.elements)
        self.assertEqual(self.apply()[1],0)
        saved=copy.deepcopy(self.cp)
        self.cp=copy.deepcopy(saved)  # a fresh process loads the checkpoint
        self.assertEqual(self.apply()[1],0)
        for e in self.elements.values():e.link=None  # metadata rolled back by Undo
        self.registries.clear()
        self.assertEqual(self.apply()[1],0)
        self.assertEqual(list(self.elements),original)
        self.assertEqual(len(self.created),1)

    def test_update_keeps_the_unique_id_and_offline_local_edit_is_preserved(self):
        self.apply();uid=next(iter(self.elements))
        self.remote["walls"][0]["points"][0][0]=100.
        self.assertEqual(self.apply()[1],1)
        self.assertEqual(list(self.elements),[uid])
        self.elements[uid].record["points"][0][0]=150.
        self.assertEqual(self.apply()[1],0)
        self.assertEqual(self.elements[uid].record["points"][0][0],150.)
        self.remote["walls"][0]["points"][0][0]=200.
        with self.assertRaisesRegex(BridgeError,"Конфликт"):self.apply()
        self.assertEqual(self.elements[uid].record["points"][0][0],150.)

    def test_missing_known_element_is_not_recreated(self):
        self.apply();self.elements.clear()
        with self.assertRaisesRegex(BridgeError,"отсутствует"):self.apply()
        self.assertEqual(len(self.created),1)

    def test_floor_edit_then_new_wall_keeps_identity_and_continues_exchange(self):
        self.remote["walls"]=[]
        self.remote["slabs"]=[dict(id="10",level_id="1",z_mm=0.,thickness_mm=200.,
            points=[[0.,0.],[4000.,0.],[4000.,4000.],[0.,4000.]])]
        self.assertEqual(self.apply()[1],1)
        floor_uid=self.created[0]
        self.remote["slabs"][0]["points"]=[[0.,0.],[6000.,0.],[6000.,4000.],[0.,4000.]]
        self.assertEqual(self.apply()[1],1)
        self.assertEqual(self.created,[floor_uid])
        self.assertEqual(self.elements[floor_uid].record["points"],self.remote["slabs"][0]["points"])
        self.remote["walls"]=copy.deepcopy(model()["walls"])
        self.remote["walls"][0].pop("revit_id")
        self.assertEqual(self.apply()[1],1)
        self.assertEqual(self.apply()[1],0)
        self.assertEqual(len(self.created),2)
        self.assertEqual(self.cp["known"]["slabs"]["10"],floor_uid)

    def test_absent_floor_in_snapshot_does_not_block_new_wall_or_reconnect(self):
        self.remote["walls"]=[]
        floor=dict(id="10",level_id="1",z_mm=0.,thickness_mm=200.,
            points=[[0.,0.],[4000.,0.],[4000.,4000.],[0.,4000.]])
        self.remote["slabs"]=[copy.deepcopy(floor)]
        self.apply();floor_uid=self.created[0]
        self.remote["slabs"]=[]
        self.remote["walls"]=copy.deepcopy(model()["walls"])
        self.remote["walls"][0].pop("revit_id")
        self.assertEqual(self.apply("fem2revit")[1],1)
        self.assertIn(floor_uid,self.elements)
        self.assertTrue(any("10" in text for text in self.cp["notices"]))
        self.cp=copy.deepcopy(self.cp)
        self.assertEqual(self.apply("fem2revit")[1],0)
        floor["points"][1][0]=5000.
        self.remote["slabs"]=[floor]
        self.assertEqual(self.apply("fem2revit")[1],1)
        self.assertEqual(self.cp["known"]["slabs"]["10"],floor_uid)
        self.assertEqual(len(self.created),2)

    def test_master_overwrites_receiver_edit_without_recreating(self):
        self.apply("fem2revit");uid=self.created[0]
        self.elements[uid].record["points"][0][0]=150.
        self.remote["walls"][0]["points"][0][0]=200.
        self.assertEqual(self.apply("fem2revit")[1],1)
        self.assertEqual(self.elements[uid].record["points"][0][0],200.)
        self.assertEqual(self.created,[uid])

    def test_deletions_require_complete_inventory_and_preserve_unlinked(self):
        self.apply("fem2revit");uid=self.created[0]
        unrelated=self.Wall();unrelated.UniqueId="unrelated";unrelated.record={};unrelated.link=None
        self.elements[unrelated.UniqueId]=unrelated
        self.remote["walls"]=[]
        removed=[]
        self.ns["delete_linked_revit"]=lambda doc,e,*args:(removed.append(e.UniqueId),self.elements.pop(e.UniqueId))
        self.remote["sync"]=dict(version=1,source_ids={})
        self.assertEqual(self.apply("fem2revit")[1],0)
        self.assertIn(uid,self.elements)
        self.remote["sync"]["source_ids"]={kind:[] for kind in self.ns["SYNC_KINDS"]}
        self.assertEqual(self.apply("fem2revit")[1],1)
        self.assertEqual(removed,[uid]);self.assertIn("unrelated",self.elements)
        self.assertEqual(self.apply("fem2revit")[1],0)
        self.assertNotIn("1",self.cp["known"]["walls"])

    def test_unsupported_source_is_not_a_deletion_and_receiver_can_be_restored(self):
        self.apply("fem2revit");uid=self.created[0]
        wall=self.remote["walls"].pop()
        self.remote["sync"]=dict(version=1,source_ids={kind:[] for kind in self.ns["SYNC_KINDS"]})
        self.remote["sync"]["source_ids"]["walls"]=["1"]
        self.assertEqual(self.apply("fem2revit")[1],0)
        self.assertIn(uid,self.elements)
        self.remote["walls"]=[dict(wall,revit_id=uid)]
        del self.elements[uid]
        self.assertEqual(self.apply("fem2revit")[1],1)
        self.assertNotEqual(self.cp["known"]["walls"]["1"],uid)
        self.assertEqual(self.apply("fem2revit")[1],0)

    def test_deleting_floor_also_clears_its_sketch_hole_binding(self):
        self.remote["walls"]=[]
        self.remote["slabs"]=[dict(id="10",level_id="1",z_mm=0.,thickness_mm=200.,
            points=[[0.,0.],[4000.,0.],[4000.,4000.],[0.,4000.]])]
        self.apply("fem2revit");uid=self.created[0]
        self.cp["known"]["holes"]={"20":uid+"#loop:1"}
        self.ns["sketch_hole_record"]=lambda *args:dict(points=[])
        self.ns["delete_linked_revit"]=lambda doc,e,*args:self.elements.pop(e.UniqueId)
        self.remote["slabs"]=[]
        self.remote["sync"]=dict(version=1,source_ids={kind:[] for kind in self.ns["SYNC_KINDS"]})
        self.assertEqual(self.apply("fem2revit")[1],1)
        self.assertFalse(self.elements);self.assertFalse(self.cp["known"]["holes"])


class DirectionPolicy(unittest.TestCase):
    def test_binding_ack_never_echoes_receiver_geometry(self):
        ns=namespace();source=model();source["document_id"]=None
        source["walls"][0].pop("revit_id")
        cp=dict(known=dict(walls={"1":"new-uid"}))
        ack=ns["fem_binding_ack"](source,cp,"doc-1")
        self.assertEqual(ack["walls"][0]["points"],source["walls"][0]["points"])
        self.assertEqual(ack["walls"][0]["revit_id"],"new-uid")
        self.assertEqual(ack["sync"]["direction"],"fem2revit")
        self.assertNotIn("revit_id",source["walls"][0])
        self.assertEqual(ns["sync_direction"](False),"fem2revit")
        self.assertEqual(ns["sync_direction"](True),"revit2fem")

    def test_revit_master_deletes_only_missing_linked_records_and_keeps_unreadable(self):
        ns=namespace();source=model();source["sync"]=dict(version=1)
        unreadable=dict(source["walls"][0],id="2",revit_id="present-but-unsupported")
        unlinked=dict(source["walls"][0],id="3");unlinked.pop("revit_id")
        source["walls"] += [unreadable,unlinked]
        class Native:pass
        doc=NS(ProjectInformation=NS(UniqueId="doc-1"),GetElement=lambda uid:Native() if uid=="present-but-unsupported" else None)
        local=copy.deepcopy(source);local["walls"]=[]
        ns.update(DB=NS(Floor=Native,Wall=Native,Opening=Native,FamilyInstance=Native),
            collect=lambda *args:[],get_schema=lambda **kw:None,
            collect_revit_model=lambda *args:(local,["Не прочитана стена 2"]))
        cp={};result=ns["collect_revit_master"](doc,None,source,"https://fem.rconcrete.ru",cp)
        self.assertEqual([r["id"] for r in result["walls"]],["2","3"])
        self.assertEqual(result["sync"]["deleted"],[dict(kind="walls",id="1",revit_id="uid-1")])
        self.assertIn("2",cp["notices"][0])
        self.assertEqual(len(source["walls"]),3)

    def test_delete_rejects_cascade_into_unrelated_host(self):
        ns=namespace()
        class Host:pass
        root=Host();root.Id=1;root.UniqueId="linked";root.Pinned=False
        other=Host();other.Id=2;other.UniqueId="unrelated"
        root.GetDependentElements=lambda arg:[2];other.GetDependentElements=lambda arg:[]
        doc=NS(GetElement=lambda id_:other,Delete=lambda id_:[1,2])
        ns.update(DB=NS(HostObject=Host,FamilyInstance=type("Family",(),{}),Opening=type("Opening",(),{})),
            any_mark=lambda *args:dict(scope="scope"))
        with self.assertRaisesRegex(BridgeError,"посторонний"):
            ns["delete_linked_revit"](doc,root,None,"scope",{"linked"})
        ns["delete_linked_revit"](doc,root,None,"scope",{"linked","unrelated"})
        root.Pinned=True
        with self.assertRaisesRegex(BridgeError,"закреплён"):
            ns["delete_linked_revit"](doc,root,None,"scope",{"linked","unrelated"})


if __name__=="__main__":unittest.main()
