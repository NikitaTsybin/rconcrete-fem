"""Managed event targets without Python.NET's Python-callable delegate emitter."""


def callback_registry():
    return sys.modules.setdefault(_REGISTRY, types.ModuleType(_REGISTRY))


def callback_type(interface, application_type):
    from Python.Runtime import Py, PyObject
    from System import Array, Type, Object, String, Void, IDisposable
    from System.Reflection import AssemblyName, TypeAttributes, MethodAttributes, FieldAttributes
    from System.Reflection.Emit import AssemblyBuilder, AssemblyBuilderAccess, OpCodes
    registry = callback_registry()
    cached = getattr(registry, "managed_callback_type_v2", None)
    if cached is not None:
        return cached
    assembly = AssemblyBuilder.DefineDynamicAssembly(AssemblyName("RconcreteDynamoCallbackV2"), AssemblyBuilderAccess.Run)
    module = assembly.DefineDynamicModule("Callback")
    builder = module.DefineType("RconcreteDynamoCallbackV2.Handler", TypeAttributes.Public | TypeAttributes.Class)
    builder.AddInterfaceImplementation(interface)
    builder.DefineDefaultConstructor(MethodAttributes.Public)
    key = builder.DefineField("CallbackName", clr.GetClrType(String), FieldAttributes.Public)
    py = clr.GetClrType(Py)
    obj = clr.GetClrType(PyObject)
    managed_object = clr.GetClrType(Object)
    text = clr.GetClrType(String)
    disposable = clr.GetClrType(IDisposable)
    void = clr.GetClrType(Void)
    signature = lambda *args: Array[Type](args)

    # Python.NET 2.x in CPython3 can fail while creating EventHandler/Action
    # from a Python function. All delegates below target this CLR method instead.
    # The Python call happens through public PyObject APIs, with explicit GIL
    # ownership and finally cleanup of every temporary Python reference.
    invoke = builder.DefineMethod("OnEvent", MethodAttributes.Public, void,
                                  signature(managed_object, managed_object))
    il = invoke.GetILGenerator()
    gil = il.DeclareLocal(disposable)
    values = [il.DeclareLocal(obj) for _ in range(5)]
    imported, function, sender, args, result = values
    il.Emit(OpCodes.Call, py.GetMethod("GIL", signature()))
    il.Emit(OpCodes.Stloc, gil)
    il.BeginExceptionBlock()
    il.Emit(OpCodes.Ldstr, _REGISTRY)
    il.Emit(OpCodes.Call, py.GetMethod("Import", signature(text)))
    il.Emit(OpCodes.Stloc, imported)
    il.Emit(OpCodes.Ldloc, imported)
    il.Emit(OpCodes.Ldarg_0)
    il.Emit(OpCodes.Ldfld, key)
    il.Emit(OpCodes.Callvirt, obj.GetMethod("GetAttr", signature(text)))
    il.Emit(OpCodes.Stloc, function)
    convert = obj.GetMethod("FromManagedObject", signature(managed_object))
    for opcode, local in [(OpCodes.Ldarg_1, sender), (OpCodes.Ldarg_2, args)]:
        il.Emit(opcode)
        il.Emit(OpCodes.Call, convert)
        il.Emit(OpCodes.Stloc, local)
    il.Emit(OpCodes.Ldloc, function)
    il.Emit(OpCodes.Ldc_I4_2)
    il.Emit(OpCodes.Newarr, obj)
    for opcode, local in [(OpCodes.Ldc_I4_0, sender), (OpCodes.Ldc_I4_1, args)]:
        il.Emit(OpCodes.Dup)
        il.Emit(opcode)
        il.Emit(OpCodes.Ldloc, local)
        il.Emit(OpCodes.Stelem_Ref)
    il.Emit(OpCodes.Callvirt, obj.GetMethod("Invoke", signature(obj.MakeArrayType())))
    il.Emit(OpCodes.Stloc, result)
    il.BeginFinallyBlock()
    for local in reversed(values):
        skip = il.DefineLabel()
        il.Emit(OpCodes.Ldloc, local)
        il.Emit(OpCodes.Brfalse, skip)
        il.Emit(OpCodes.Ldloc, local)
        il.Emit(OpCodes.Callvirt, obj.GetMethod("Dispose", signature()))
        il.MarkLabel(skip)
    il.Emit(OpCodes.Ldloc, gil)
    il.Emit(OpCodes.Callvirt, disposable.GetMethod("Dispose"))
    il.EndExceptionBlock()
    il.Emit(OpCodes.Ret)

    execute = builder.DefineMethod("Execute", MethodAttributes.Public | MethodAttributes.Virtual,
                                    void, signature(application_type))
    il = execute.GetILGenerator()
    il.Emit(OpCodes.Ldarg_0)
    il.Emit(OpCodes.Ldarg_1)
    il.Emit(OpCodes.Ldnull)
    il.Emit(OpCodes.Call, invoke)
    il.Emit(OpCodes.Ret)
    builder.DefineMethodOverride(execute, interface.GetMethod("Execute"))
    name = builder.DefineMethod("GetName", MethodAttributes.Public | MethodAttributes.Virtual,
                                 text, signature())
    il = name.GetILGenerator()
    il.Emit(OpCodes.Ldstr, "Rconcrete FEM Dynamo sync")
    il.Emit(OpCodes.Ret)
    builder.DefineMethodOverride(name, interface.GetMethod("GetName"))
    cached = builder.CreateType()
    registry.managed_callback_type_v2 = cached
    return cached


def create_callback(callback, interface, application_type, delegate_type=None):
    from System import Delegate
    handler_type = callback_type(interface, application_type)
    handler = create_clr_instance(handler_type)
    name = "callback_" + uuid.uuid4().hex
    setattr(callback_registry(), name, callback)
    handler.CallbackName = name
    try:
        if delegate_type is None:
            return handler
        delegate = Delegate.CreateDelegate(clr.GetClrType(delegate_type), handler, handler_type.GetMethod("OnEvent"))
        return delegate, handler
    except Exception:
        release_callback(handler)
        raise


def create_clr_instance(handler_type):
    from System import Array, Object, Type
    # CPython3's legacy binder can reject Activator.CreateInstance(RuntimeType).
    # Resolve the parameterless constructor explicitly; Invoke receives a CLR
    # object array rather than asking the binder to select an Activator overload.
    constructor = handler_type.GetConstructor(Type.EmptyTypes)
    if constructor is None:
        raise BridgeError("У CLR-обработчика обмена нет конструктора без параметров.")
    return constructor.Invoke(Array[Object]([]))


def release_callback(handler):
    name = handler.CallbackName
    if name:
        registry = callback_registry()
        if hasattr(registry, name):
            delattr(registry, name)
        handler.CallbackName = None


def event_callback(callback, delegate_type):
    clr.AddReference("RevitAPIUI")
    from Autodesk.Revit import UI
    return create_callback(callback, clr.GetClrType(UI.IExternalEventHandler),
                           clr.GetClrType(UI.UIApplication), delegate_type)


def bind_clr_event(target, name, delegate, add=True):
    from System import Array, Object
    # Python.NET 2.x's event += wraps even an existing CLR delegate in a new
    # Python dispatcher. Call the event accessor directly to bypass that emitter
    # for BOTH subscription and removal, retaining the identical CLR delegate.
    event = target.GetType().GetEvent(name)
    if event is None:
        raise BridgeError("Не найдено событие Revit: {}.".format(name))
    method = event.GetAddMethod() if add else event.GetRemoveMethod()
    if method is None:
        raise BridgeError("Недоступен обработчик события Revit: {}.".format(name))
    method.Invoke(target, Array[Object]([delegate]))


def sketch_failure_type(interface, accessor_type, warning, continue_value, rollback_value):
    """CLR-only failure policy: cancel invalid edits instead of opening dialogs."""
    from System import Array, Type
    from System.Reflection import AssemblyName, TypeAttributes, MethodAttributes
    from System.Reflection.Emit import AssemblyBuilder, AssemblyBuilderAccess, OpCodes
    registry = callback_registry()
    cached = getattr(registry, "sketch_failure_type_v1", None)
    if cached is not None:
        return cached
    assembly = AssemblyBuilder.DefineDynamicAssembly(AssemblyName("RconcreteSketchFailures"), AssemblyBuilderAccess.Run)
    builder = assembly.DefineDynamicModule("Failures").DefineType("RconcreteSketchFailures.Handler", TypeAttributes.Public | TypeAttributes.Class)
    builder.AddInterfaceImplementation(interface)
    builder.DefineDefaultConstructor(MethodAttributes.Public)
    contract = interface.GetMethod("PreprocessFailures")
    method = builder.DefineMethod("PreprocessFailures", MethodAttributes.Public | MethodAttributes.Virtual,
                                   contract.ReturnType, Array[Type]([accessor_type]))
    il = method.GetILGenerator()
    clean = il.DefineLabel()
    il.Emit(OpCodes.Ldarg_1)
    il.Emit(OpCodes.Callvirt, accessor_type.GetMethod("GetSeverity"))
    il.Emit(OpCodes.Ldc_I4, warning)
    il.Emit(OpCodes.Blt, clean)
    il.Emit(OpCodes.Ldc_I4, rollback_value)
    il.Emit(OpCodes.Ret)
    il.MarkLabel(clean)
    il.Emit(OpCodes.Ldc_I4, continue_value)
    il.Emit(OpCodes.Ret)
    builder.DefineMethodOverride(method, contract)
    cached = builder.CreateType()
    registry.sketch_failure_type_v1 = cached
    return cached
