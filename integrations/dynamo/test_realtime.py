"""Offline protocol/lifecycle tests. No Autodesk runtime is simulated as a real Revit."""
import copy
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
from contextlib import contextmanager
from pathlib import Path
from types import SimpleNamespace as NS

ROOT = Path(__file__).resolve().parent


class BridgeError(Exception):
    pass


def namespace():
    ns = {"BridgeError": BridgeError}
    for filename in ("sync_core.py", "realtime.py"):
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
        self.assertEqual([i["Type2"] for i in graph["Inputs"]],["string","boolean"])
        self.assertEqual([i["Name"] for i in graph["Inputs"]],["Код обмена","Синхронизация в реальном времени"])
        self.assertEqual(len([n for n in graph["View"]["NodeViews"] if n["IsSetAsInput"]]),2)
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
        c.idling_handler=c.changed_handler=c.closing_handler="handler"
        events=[Event(),Event(),Event()]
        c.uiapp=NS(Idling=events[0],Application=NS(DocumentChanged=events[1],DocumentClosing=events[2]))
        c._subscriptions=["idle","changed","closing"]
        c.stop();c.stop()
        self.assertTrue(c.stop_event.is_set())
        self.assertTrue(all(not e.items for e in events))

    def test_repeated_graph_run_replaces_the_previous_controller(self):
        ns=namespace()
        name="_rconcrete_fem_test_registry_"+uuid.uuid4().hex
        ns["_REGISTRY"]=name
        order=[]
        class Fake:
            def __init__(self,*args):self.status="old status"
            def start(self):order.append("start")
            def stop(self):order.append("stop")
        ns["LiveController"]=Fake
        try:
            ns["synchronize_models"]("code",True)
            ns["synchronize_models"]("code",True)
            self.assertEqual(order,["start","stop","start"])
        finally:sys.modules.pop(name,None)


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
        def by_id(doc,records,marked,cls):
            result=dict(marked)
            for r in records:
                e=doc.GetElement(r.get("revit_id"))
                if r["id"] not in result and isinstance(e,cls):result[r["id"]]=(e,None)
            return result
        def mark(e,schema,scope,kind,record,level=None):
            e.link=dict(scope=scope,kind=kind,baseline=copy.deepcopy(record))
        def create(doc,level,r,short):
            e=Wall();e.UniqueId="created-"+str(len(self.created));e.record=copy.deepcopy(r)
            self.created.append(e.UniqueId);self.elements[e.UniqueId]=e;return e
        @contextmanager
        def group(*args):yield NS(Assimilate=lambda:"committed")
        self.ns.update(DB=NS(Floor=Floor,Wall=Wall,Opening=Opening,FamilyInstance=Family,Level=Level,
                            TransactionGroup=lambda *args:None,TransactionStatus=NS(Committed="committed")),
            ES=NS(ExtensibleStorageFilter=lambda *args:None), SCHEMA_ID="schema",
            get_schema=lambda **kwargs:"schema", by_model_id=by_id, scoped_elements=scoped, collect=collect,
            registry_read=lambda doc:copy.deepcopy(self.registries),
            registry_write=lambda doc,scope,r:self.registries.update({scope:copy.deepcopy(r)}),
            live_mark=mark,read_mark=lambda e,*args:getattr(e,"link",None),
            Levels=lambda *args:None,live_read=lambda doc,e,*args:dict(copy.deepcopy(e.record),revit_id=e.UniqueId),
            update_live_element=lambda doc,e,kind,before,after,*args:setattr(e,"record",copy.deepcopy(after)),
            create_wall=create,create_floor=create,create_opening=create,create_beam=create,create_column=create,
            mm=lambda value:value,LEVEL_TOLERANCE_MM=.5,transaction_scope=group,run_transaction=lambda doc,fn:fn())
        self.remote=model();self.remote["document_id"]=None;self.remote["walls"][0].pop("revit_id")
        self.remote["levels"]=[dict(id="1",z_mm=0.)]
        self.cp=dict(scope=self.ns["stable_scope"]("https://fem.rconcrete.ru",self.remote),
                     document_id="doc-1",known={},records={})

    def apply(self):
        return self.ns["apply_live_model"](self.doc,self.remote,"https://fem.rconcrete.ru",self.cp)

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


if __name__=="__main__":unittest.main()
