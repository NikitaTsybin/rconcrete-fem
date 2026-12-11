"""Build the self-contained Dynamo graph from the embedded Python sources."""

import argparse
import json
from pathlib import Path
from uuid import NAMESPACE_URL, uuid5


ROOT = Path(__file__).resolve().parent
NAME = "Revit_FEM_Exchange"
ENTRYPOINT = """try:
    operation = send if IN[2] else receive
    OUT = operation(IN[0], IN[1])
except Exception as error:
    OUT = show_error(error)
"""


def build(stem, script, operation, live=False):
    def identifier(name):
        return uuid5(NAMESPACE_URL, "https://fem.rconcrete.ru/dynamo/{}/{}".format(stem, name)).hex

    def port(key, name, description):
        return {
            "Id": identifier(key), "Name": name, "Description": description,
            "UsingDefaultValue": False, "Level": 2, "UseLevels": False,
            "KeepListStructure": False,
        }

    def node(key, concrete_type, node_type, inputs, outputs, description, **data):
        return {
            "ConcreteType": concrete_type, "Id": identifier(key), "NodeType": node_type,
            "Inputs": inputs, "Outputs": outputs, "Replication": "Disabled",
            "Description": description, **data,
        }

    def view(item, name, x, y):
        return {
            "Id": item["Id"], "Name": name, "IsSetAsInput": False, "IsSetAsOutput": False,
            "Excluded": False, "ShowGeometry": False, "X": x, "Y": y,
        }

    inputs = [
        ("site", "Адрес сайта FEM", "https://fem.rconcrete.ru"),
        ("exchange-code", "Код обмена", ""),
        ("send-to-fem", "Отправить в FEM", False),
        ("run", "Номер запуска", "1"),
    ]
    if live:
        inputs = [("exchange-code", "Код обмена", ""),
                  ("realtime", "Синхронизация в реальном времени", False),
                  ("revit-primary", "Revit2FEM (True) / FEM2Revit (False)", False)]
    nodes = []
    views = []
    for index, (key, label, default) in enumerate(inputs):
        is_boolean = isinstance(default, bool)
        input_class = "BoolSelector" if is_boolean else "StringInput"
        item = node(
            key, f"CoreNodeModels.Input.{input_class}, CoreNodeModels",
            "BooleanInputNode" if is_boolean else "StringInputNode",
            [], [port(key + "-out", "", "Логическое значение" if is_boolean else "Строка")],
            label, InputValue=default,
        )
        nodes.append(item)
        item_view = view(item, label, 20, 105 * index + 70)
        item_view["IsSetAsInput"] = live
        views.append(item_view)
    python = node(
        "code-node", "PythonNodeModels.PythonNode, PythonNodeModels", "PythonScriptNode",
        [port(key + "-in", "IN[{}]".format(index), label) for index, (key, label, _) in enumerate(inputs)],
        [port("python-out", "OUT", "Итог обмена")], operation,
        Code=script, Engine="CPython3", VariableInputPorts=True,
    )
    watch = node(
        "watch", "CoreNodeModels.Watch, CoreNodeModels", "ExtensionNode",
        [port("watch-in", "", "Итог обмена")], [port("watch-out", "", "Сообщение")],
        "Итог обмена", WatchWidth=380.0, WatchHeight=220.0,
    )
    if live:
        python["Code"] = script.replace("__FEM_SYNC_NODE_ID__", python["Id"])
    nodes.extend((python, watch))
    views.extend((view(python, operation, 365, 225), view(watch, "Итог обмена", 650, 195)))
    if live:
        views[-1]["IsSetAsOutput"] = True
    edges = [(item["Outputs"][0], target) for item, target in zip(nodes, python["Inputs"])]
    edges.append((python["Outputs"][0], watch["Inputs"][0]))
    return {
        "Uuid": str(uuid5(NAMESPACE_URL, "https://fem.rconcrete.ru/dynamo/" + stem)),
        "IsCustomNode": False, "Description": operation, "Name": operation if live else stem,
        "ElementResolver": {"ResolutionMap": {}},
        "Inputs": [{"Id": identifier(key), "Name": label,
                    "Type": "boolean" if isinstance(default, bool) else "string",
                    "Type2": "boolean" if isinstance(default, bool) else "string",
                    "Value": str(default).lower() if isinstance(default, bool) else default,
                    "Description": label} for key, label, default in inputs] if live else [],
        "Outputs": [{"Id": watch["Id"], "Name": "Итог синхронизации", "Type": "string",
                     "InitialValue": "", "Description": "Состояние при запуске графа"}] if live else [],
        "Nodes": nodes,
        "Connectors": [
            {"Start": a["Id"], "End": b["Id"], "Id": identifier("connector-" + str(i)), "IsHidden": "False"}
            for i, (a, b) in enumerate(edges)
        ],
        "Dependencies": [], "NodeLibraryDependencies": [], "Bindings": [],
        "ExtensionWorkspaceData": [], "GraphDocumentationURL": None, "Author": "Rconcrete FEM",
        "View": {
            "Dynamo": {
                "ScaleFactor": 1.0, "HasRunWithoutCrash": True, "IsVisibleInDynamoLibrary": True,
                "Version": "3.0.0.0", "RunType": "Manual", "RunPeriod": "100",
            },
            "NodeViews": views,
            "Notes": [{
                "Id": identifier("instructions"),
                "Text": ("Граф 2026.12.01.7: выбор основной модели.\n"
                         "FEM2Revit=False: основная FEM; Revit2FEM=True: основной Revit.\n"
                         "Переносятся удаления только связанных объектов.\n"
                         "Dynamo Player: код, realtime и основная модель. Запуск — штатная кнопка ▶.\n"
                         "Для остановки снимите realtime и запустите граф.\n"
                         "Сохраните FEM и Revit, чтобы сохранить связи после перезапуска." if live else
                    "Вставьте код из FEM и нажмите Run.\n"
                    "Отправить в FEM: False — получить из FEM · True — отправить правки.\n"
                    "При повторе в том же режиме измените номер запуска."
                ),
                "X": 20, "Y": 10,
            }],
            "Annotations": [], "ConnectorPins": [], "X": 0.0, "Y": 0.0, "Zoom": 1.0,
        },
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="Verify the embedded script and graph file.")
    args = parser.parse_args()
    sources = ("common.py", "members.py", "fem_to_revit.py", "revit_to_fem.py", "sync_core.py")
    script = "\n\n".join((ROOT / name).read_text(encoding="utf-8") for name in sources) + "\n\n" + ENTRYPOINT
    compile(script, NAME, "exec")
    path = ROOT / (NAME + ".dyn")
    graph = build(NAME, script, "Обмен Revit ↔ FEM")
    if args.check:
        if json.loads(path.read_text(encoding="utf-8")) != graph:
            parser.error("{} отличается от сгенерированного графа".format(path.name))
    else:
        path.write_text(json.dumps(graph, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(path.name)
    live_sources = sources + ("clr_callbacks.py", "floor_sketch.py", "directional.py", "realtime.py")
    live_entry = '''
FEM_SYNC_NODE_ID = "__FEM_SYNC_NODE_ID__"
FEM_SYNC_BUILD = "2026.12.01.7"
try:
    OUT = synchronize_models(IN[0], IN[1], IN[2] if len(IN)>2 else False)
except Exception as error:
    OUT = show_error(error)
OUT = "{}\\nВерсия графа: {}".format(OUT, FEM_SYNC_BUILD)
'''
    live_script = "\n\n".join((ROOT / name).read_text(encoding="utf-8") for name in live_sources) + live_entry
    compile(live_script, "Revit_FEM_Sync", "exec")
    graph = build("Revit_FEM_Sync", live_script, "Синхронизировать модели", live=True)
    path = ROOT / "Синхронизировать модели.dyn"
    if args.check:
        if json.loads(path.read_text(encoding="utf-8")) != graph:
            parser.error("{} отличается от исходников".format(path.name))
    else:
        path.write_text(json.dumps(graph, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(path.name)


if __name__ == "__main__":
    main()
