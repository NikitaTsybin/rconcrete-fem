"""Sketch/transaction sequencing stand-ins; actual Revit still needs UI testing."""
import ast
import copy
import math
import unittest
from pathlib import Path
from types import SimpleNamespace as NS
from test_realtime import namespace, BridgeError


class Point:
    def __init__(self,x,y,z):self.X,self.Y,self.Z=x,y,z
    def DistanceTo(self,other):return math.dist((self.X,self.Y,self.Z),(other.X,other.Y,other.Z))


class Line:
    IsBound=True
    def __init__(self,a,b,id_=None):self.points=(a,b);self.Reference=NS(ElementId=id_)
    def GetEndPoint(self,i):return self.points[i]
    def CreateReversed(self):return Line(self.points[1],self.points[0])
    @staticmethod
    def CreateBound(a,b):return Line(a,b)


class CurveElement:
    Pinned=False
    def __init__(self,id_,curve):self.Id=id_;self.GeometryCurve=curve
    @property
    def GeometryCurve(self):return self.curve
    @GeometryCurve.setter
    def GeometryCurve(self,curve):curve.Reference=NS(ElementId=self.Id);self.curve=curve


class CurveLoop(list):
    def Append(self,curve):self.append(curve)


class ManagedList(list):
    @classmethod
    def __class_getitem__(cls,item):return cls
    def Add(self,value):self.append(value)


class FloorSketch(unittest.TestCase):
    def make(self,holes=False,shuffled=False):
        ns=namespace()
        common=Path(__file__).with_name('common.py')
        wanted={'same_outline','near','polygon_area','read_curve_loop','line_segments','xyz','xy','contains'}
        nodes=[n for n in ast.parse(common.read_text(encoding='utf-8')).body if isinstance(n,ast.FunctionDef) and n.name in wanted]
        exec(compile(ast.Module(body=nodes,type_ignores=[]),str(common),'exec'),ns)
        ns.update(math=math,GEOMETRY_TOLERANCE_MM=.01,internal=lambda x:x,mm=lambda x:x,List=ManagedList)
        loops=[[[0.,0.],[10.,0.],[10.,10.],[0.,10.]]]
        if holes:loops.append([[2.,2.],[3.,2.],[3.,3.],[2.,3.]])
        self.elements={};self.ids=[];self.actions=[];self.parameters=[];self.count=0
        for loop in loops:
            ids=[]
            for a,b in zip(loop,loop[1:]+loop[:1]):
                id_='curve-'+str(self.count);self.count+=1
                self.elements[id_]=CurveElement(id_,Line(Point(*a,0),Point(*b,0),id_));ids.append(id_)
            self.ids.append(ids)
        if shuffled:
            self.ids[0]=self.ids[0][::2]+self.ids[0][1::2]
            for id_ in self.ids[0][1::2]:
                element=self.elements[id_];element.GeometryCurve=element.GeometryCurve.CreateReversed()
        test=self
        class Sketch:
            Id='sketch'
            SketchPlane=NS(GetPlane=lambda:NS(Origin=Point(0,0,0),Normal=Point(0,0,1)))
            @property
            def Profile(self):return [[test.elements[id_].GeometryCurve for id_ in loop] for loop in test.ids]
        sketch=Sketch()
        floor=NS(Pinned=False,SketchId='sketch',Id='floor',UniqueId='unchanged-floor-id')
        doc=NS(IsModifiable=False)
        doc.GetElement=lambda id_:sketch if id_=='sketch' else self.elements.get(id_)
        def state():return copy.deepcopy((self.elements,self.ids))
        def restore(value):self.elements,self.ids=copy.deepcopy(value)
        class Scope:
            def __init__(self,*args):self.IsActive=False;self.original=state()
            @property
            def IsPermitted(self):return not doc.IsModifiable
            def IsSketchEditingSupported(self,id_):return id_=='sketch'
            def Start(self,id_):
                test.assertFalse(doc.IsModifiable);test.actions.append('start');self.IsActive=True
            def Commit(self,policy):
                test.assertFalse(doc.IsModifiable);test.actions.append('commit');self.IsActive=False
                if getattr(doc,'reject',False):restore(self.original)
            def Cancel(self):test.actions.append('cancel');restore(self.original);self.IsActive=False
            def Dispose(self):test.actions.append('dispose')
        def transaction(doc,action):
            self.assertFalse(doc.IsModifiable)
            saved=state();doc.IsModifiable=True
            try:return action()
            except Exception:restore(saved);raise
            finally:doc.IsModifiable=False
        def delete(id_):
            self.assertTrue(doc.IsModifiable)
            self.elements.pop(id_);self.ids[0].remove(id_);return [id_]
        def new_curve(curve,plane):
            self.assertTrue(doc.IsModifiable)
            if getattr(doc,'fail_curve',False):raise BridgeError('Revit rejected curve')
            id_='curve-'+str(self.count);self.count+=1
            self.elements[id_]=CurveElement(id_,curve);self.ids[0].append(id_)
        def outline(doc,floor):
            polygons=[ns['read_curve_loop'](curves) for curves in sketch.Profile]
            return polygons[0],list(enumerate(polygons[1:],1)),0.
        doc.Delete=delete;doc.Create=NS(NewModelCurve=new_curve)
        ns.update(DB=NS(Line=Line,XYZ=Point,CurveLoop=CurveLoop,SketchEditScope=Scope,
            BoundaryValidation=NS(IsValidHorizontalBoundary=lambda boundary:True)),run_transaction=transaction,
            floor_failure_preprocessor=lambda:object(),floor_outline=outline,
            floor_parameters=lambda doc,floor,record,level:self.parameters.append(copy.deepcopy(record)))
        before=dict(points=ns['read_curve_loop'](sketch.Profile[0]),z_mm=0.,thickness_mm=2.,level_id='1')
        return ns,doc,floor,before

    def test_vertex_edit_matches_shuffled_reversed_edges_preserves_floor_and_holes(self):
        ns,doc,floor,before=self.make(holes=True,shuffled=True)
        old=set(self.elements);hole_ids=list(self.ids[1])
        after=dict(before,points=[[0.,10.],[12.,10.],[12.,0.],[0.,0.]])
        ns['update_live_record'](doc,floor,'slabs',before,after,None,.001)
        self.assertTrue(ns['same_outline'](ns['floor_outline'](doc,floor)[0],after['points']))
        self.assertEqual(set(self.elements),old)
        self.assertEqual(self.ids[1],hole_ids)
        self.assertEqual(floor.UniqueId,'unchanged-floor-id')
        self.assertEqual(self.actions,['start','commit','dispose'])
        self.assertEqual(self.parameters,[after])

    def test_vertex_count_change_preserves_floor_identity(self):
        ns,doc,floor,before=self.make()
        after=dict(before,points=[[0.,0.],[10.,0.],[12.,5.],[10.,10.],[0.,10.]])
        ns['update_live_record'](doc,floor,'slabs',before,after,None,.001)
        self.assertTrue(ns['same_outline'](ns['floor_outline'](doc,floor)[0],after['points']))
        self.assertEqual(len(self.elements),5)
        self.assertEqual(floor.UniqueId,'unchanged-floor-id')

    def test_sketch_hole_identity_preflight_rejects_vertex_count_change(self):
        ns,doc,floor,before=self.make(holes=True)
        after=dict(before,points=[[0.,0.],[10.,0.],[12.,5.],[10.,10.],[0.,10.]])
        with self.assertRaisesRegex(BridgeError,'количества'):
            ns['update_live_record'](doc,floor,'slabs',before,after,None,.001)
        self.assertEqual(self.actions,[])

    def test_curve_failure_cancels_scope_and_preserves_original_profile(self):
        ns,doc,floor,before=self.make();doc.fail_curve=True
        after=dict(before,points=[[0.,0.],[10.,0.],[12.,5.],[10.,10.],[0.,10.]])
        with self.assertRaisesRegex(BridgeError,'rejected curve'):
            ns['update_live_record'](doc,floor,'slabs',before,after,None,.001)
        self.assertTrue(ns['same_outline'](ns['floor_outline'](doc,floor)[0],before['points']))
        self.assertEqual(self.actions,['start','cancel','dispose'])
        self.assertEqual(self.parameters,[])

    def test_revit_rollback_is_detected_before_updating_properties(self):
        ns,doc,floor,before=self.make();doc.reject=True
        after=dict(before,points=[[0.,0.],[12.,0.],[12.,10.],[0.,10.]])
        with self.assertRaisesRegex(BridgeError,'не принял'):
            ns['update_live_record'](doc,floor,'slabs',before,after,None,.001)
        self.assertEqual(self.parameters,[])
        self.assertEqual(floor.UniqueId,'unchanged-floor-id')

    def test_translation_retains_existing_transaction_path(self):
        ns,doc,floor,before=self.make();calls=[]
        ns['update_live_element']=lambda *args:calls.append(doc.IsModifiable)
        after=dict(before,points=[[x+20,y-10] for x,y in before['points']])
        ns['update_live_record'](doc,floor,'slabs',before,after,None,.001)
        self.assertEqual(calls,[True]);self.assertEqual(self.actions,[])


if __name__=='__main__':unittest.main()
