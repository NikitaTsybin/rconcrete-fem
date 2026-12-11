"""Execute the real CLR callback bridge; no Revit API or Python delegate emitter.

Optional pythonnet runtime: normal discovery skips when it is unavailable.
"""
import gc
import sys
import threading
import types
import unittest
import uuid
import weakref
from pathlib import Path

try:
    import clr
except ImportError:
    clr = None


@unittest.skipIf(clr is None, "optional pythonnet CLR runtime is not installed")
class ClrCallbacks(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from System import Array, Type, Object, String, Void
        from System.Reflection import AssemblyName, TypeAttributes, MethodAttributes
        from System.Reflection.Emit import AssemblyBuilder, AssemblyBuilderAccess
        asm = AssemblyBuilder.DefineDynamicAssembly(AssemblyName("FemCallbackTests"), AssemblyBuilderAccess.Run)
        module = asm.DefineDynamicModule("Test")
        interface = module.DefineType("FemTests.IExternalEventHandler", TypeAttributes.Public | TypeAttributes.Interface | TypeAttributes.Abstract)
        flags = MethodAttributes.Public | MethodAttributes.Abstract | MethodAttributes.Virtual
        interface.DefineMethod("Execute", flags, clr.GetClrType(Void), Array[Type]([clr.GetClrType(Object)]))
        interface.DefineMethod("GetName", flags, clr.GetClrType(String), Array[Type]([]))
        cls.interface = interface.CreateType()
        cls.application_type = clr.GetClrType(Object)
        cls.ns = dict(clr=clr, sys=sys, types=types, uuid=uuid, _REGISTRY="_fem_clr_callback_tests")
        source = Path(__file__).with_name("clr_callbacks.py")
        exec(compile(source.read_text(encoding="utf-8"), str(source), "exec"), cls.ns)

    def make(self, callback, delegate_type=None):
        return self.ns["create_callback"](callback, self.interface, self.application_type, delegate_type)

    def test_external_handler_and_typed_event_delegate_reach_python(self):
        from System import Object, EventHandler, EventArgs
        seen = []
        callback = lambda sender, args: seen.append((sender, args))
        handler = self.make(callback)
        sender = Object()
        try:
            handler.Execute(sender)
            self.assertEqual(handler.GetName(), "Rconcrete FEM Dynamo sync")
            self.assertTrue(sender.Equals(seen[0][0]))
            self.assertIsNone(seen[0][1])
        finally:
            self.ns["release_callback"](handler)
        delegate, root = self.make(callback, EventHandler[EventArgs])
        try:
            delegate.Invoke(sender, EventArgs.Empty)
            self.assertTrue(sender.Equals(seen[1][0]))
            self.assertTrue(EventArgs.Empty.Equals(seen[1][1]))
        finally:
            self.ns["release_callback"](root)

    def test_repeated_calls_release_python_temporaries_and_share_one_type(self):
        from System import EventHandler, EventArgs
        seen = []
        def callback(sender, args):
            seen.append(None)
        delegate, handler = self.make(callback, EventHandler[EventArgs])
        other = self.make(lambda sender, args: None)
        try:
            self.assertTrue(handler.GetType().Equals(other.GetType()))
            before = sys.getrefcount(callback)
            for _ in range(1000):
                delegate.Invoke(None, EventArgs.Empty)
            gc.collect()
            self.assertEqual(len(seen), 1000)
            self.assertEqual(sys.getrefcount(callback), before)
        finally:
            self.ns["release_callback"](handler)
            self.ns["release_callback"](other)

    def test_exception_cleanup_allows_next_call_and_thread_callback(self):
        from System import EventHandler, EventArgs
        seen = []
        def callback(sender, args):
            if not seen:
                seen.append("failed")
                raise ValueError("controlled callback failure")
            seen.append(threading.get_ident())
        delegate, handler = self.make(callback, EventHandler[EventArgs])
        try:
            with self.assertRaisesRegex(Exception, "controlled callback failure"):
                delegate.Invoke(None, EventArgs.Empty)
            worker = threading.Thread(target=lambda: delegate.Invoke(None, EventArgs.Empty))
            worker.start()
            worker.join(timeout=5)
            self.assertFalse(worker.is_alive(), "callback GIL was not released")
            self.assertEqual(len(seen), 2)
            self.assertNotEqual(seen[1], threading.get_ident())
        finally:
            self.ns["release_callback"](handler)

    def test_release_drops_controller_reference_and_is_idempotent(self):
        class Controller:
            def on_event(self, sender, args):
                pass
        controller = Controller()
        reference = weakref.ref(controller)
        handler = self.make(controller.on_event)
        del controller
        self.assertIsNotNone(reference())
        self.ns["release_callback"](handler)
        self.ns["release_callback"](handler)
        gc.collect()
        self.assertIsNone(reference())
        self.assertIsNone(handler.CallbackName)

    def test_real_clr_event_subscription_and_unsubscription(self):
        from System import EventHandler
        from System.ComponentModel import Component
        from Python.Runtime import PythonEngine
        from System.Reflection import BindingFlags
        cache = None
        engine = clr.GetClrType(PythonEngine)
        if engine.Assembly.GetName().Version.Major == 2:
            # Legacy += succeeds on some CLR builds but still silently emits a
            # Python dispatcher around an existing CLR delegate. Detect that
            # route even when this standalone runtime does not throw Revit's
            # RuntimeTypeBuilder error.
            flags = BindingFlags.NonPublic | BindingFlags.Public | BindingFlags.Static | BindingFlags.Instance
            manager = engine.GetProperty("DelegateManager", flags).GetValue(None, None)
            cache = manager.GetType().GetField("cache", flags).GetValue(manager)
            dispatchers_before = cache.Count
        calls = []
        delegate, handler = self.make(lambda sender, args: calls.append((sender, args)), EventHandler)
        component = Component()
        removed = Component()
        try:
            bind = self.ns["bind_clr_event"]
            bind(component, "Disposed", delegate)
            bind(removed, "Disposed", delegate)
            bind(removed, "Disposed", delegate, False)
            removed.Dispose()
            self.assertEqual(calls, [])
            component.Dispose()
            self.assertEqual(len(calls), 1)
            self.assertTrue(component.Equals(calls[0][0]))
            bind(component, "Disposed", delegate, False)
            if cache is not None:
                self.assertEqual(cache.Count, dispatchers_before, "event binding created a Python dispatcher")
        finally:
            component.Dispose()
            removed.Dispose()
            self.ns["release_callback"](handler)

    def test_sketch_failure_policy_runs_in_clr_and_rolls_back_warnings_and_errors(self):
        from System import Array, Type, Int32
        from System.Reflection import AssemblyName, TypeAttributes, MethodAttributes, FieldAttributes
        from System.Reflection.Emit import AssemblyBuilder, AssemblyBuilderAccess, OpCodes
        assembly=AssemblyBuilder.DefineDynamicAssembly(AssemblyName("FemSketchFailureTests"),AssemblyBuilderAccess.Run)
        module=assembly.DefineDynamicModule("Failures")
        builder=module.DefineType("FemTests.FailuresAccessor",TypeAttributes.Public|TypeAttributes.Class)
        builder.DefineDefaultConstructor(MethodAttributes.Public)
        field=builder.DefineField("Severity",clr.GetClrType(Int32),FieldAttributes.Public)
        method=builder.DefineMethod("GetSeverity",MethodAttributes.Public,clr.GetClrType(Int32),Array[Type]([]))
        il=method.GetILGenerator();il.Emit(OpCodes.Ldarg_0);il.Emit(OpCodes.Ldfld,field);il.Emit(OpCodes.Ret)
        accessor=builder.CreateType()
        interface=module.DefineType("FemTests.IFailuresPreprocessor",TypeAttributes.Public|TypeAttributes.Interface|TypeAttributes.Abstract)
        interface.DefineMethod("PreprocessFailures",MethodAttributes.Public|MethodAttributes.Virtual|MethodAttributes.Abstract,
                               clr.GetClrType(Int32),Array[Type]([accessor]))
        interface=interface.CreateType()
        policy_type=self.ns["sketch_failure_type"](interface,accessor,1,0,2)
        policy=self.ns["create_clr_instance"](policy_type)
        failures=self.ns["create_clr_instance"](accessor)
        for severity,result in [(0,0),(1,2),(2,2),(3,2)]:
            failures.Severity=severity
            self.assertEqual(policy.PreprocessFailures(failures),result)


if __name__ == "__main__":
    unittest.main()
