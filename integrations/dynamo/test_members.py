"""Contract tests for the embedded Dynamo code without a Revit installation."""
import ast
import math
from pathlib import Path
from types import SimpleNamespace as NS
import unittest


ROOT = Path(__file__).resolve().parent


def load_functions(filename, names, namespace):
    tree = ast.parse((ROOT / filename).read_text(encoding="utf-8"))
    selected = [node for node in tree.body if isinstance(node, (ast.FunctionDef, ast.ClassDef)) and node.name in names]
    exec(compile(ast.Module(body=selected, type_ignores=[]), filename, "exec"), namespace)


class BridgeError(Exception):
    pass


class Point:
    def __init__(self, x, y, z):
        self.X, self.Y, self.Z = x, y, z


class Line:
    IsBound = True

    def __init__(self, points):
        self.points = [Point(*p) for p in points]

    def GetEndPoint(self, index):
        return self.points[index]


class FamilyInstance:
    pass


def namespace():
    db = NS(Line=Line, FamilyInstance=FamilyInstance, Structure=NS(StructuralType=NS(Beam=1, Brace=2, Column=3)))
    ns = dict(math=math, BridgeError=BridgeError, GEOMETRY_TOLERANCE_MM=0.01,
              near=lambda a, b: math.dist(a, b) <= 0.01, mm=lambda x: x, DB=db)
    load_functions("members.py", {
        "dot3", "cross3", "member_basis", "section_angle", "angle_difference",
        "member_geometry", "rectangular_section", "is_member", "read_member",
    }, ns)
    return ns


class Members(unittest.TestCase):
    def test_roll_matches_physical_width_and_height_for_oblique_and_vertical_axes(self):
        ns = namespace()
        fixtures = [
            ([[0, 0, 0], [6000, 0, 0]], [0, 1, 0], [0, 0, 1]),
            ([[0, 0, 0], [0, 6000, 0]], [-1, 0, 0], [0, 0, 1]),
            ([[0, 0, -200], [0, 0, 4000]], [1, 0, 0], [0, 1, 0]),
            ([[0, 0, 0], [6000, 0, 4500]], [0, 1, 0], [-0.6, 0, 0.8]),
        ]
        for points, expected_y, expected_z in fixtures:
            x, y, z = ns["member_basis"](points)
            for actual, expected in zip(y, expected_y):
                self.assertAlmostEqual(actual, expected)
            for actual, expected in zip(z, expected_z):
                self.assertAlmostEqual(actual, expected)
            self.assertAlmostEqual(ns["dot3"](x, y), 0)
            self.assertAlmostEqual(ns["dot3"](x, z), 0)
            for angle in [-3.0, -0.8, 0, 0.7, 2.9]:
                normal = [-math.sin(angle)*a + math.cos(angle)*b for a, b in zip(expected_y, expected_z)]
                actual = ns["section_angle"](points, normal)
                self.assertAlmostEqual(ns["angle_difference"](actual, angle), 0)
                self.assertAlmostEqual(ns["angle_difference"](actual+math.pi, angle), 0)

    def test_geometry_uses_center_axis_and_retains_original_end_order(self):
        ns = namespace()
        points = [[100, 200, 150], [6100, 200, 3150]]
        _, y, z = ns["member_basis"](points)
        angle = 0.43
        normal = Point(*[-math.sin(angle)*a+math.cos(angle)*b for a, b in zip(y, z)])
        disposed = []
        # Numerical feet/mm conversion noise must not produce an edit/undo.
        measured = [[v+0.000003 for v in point] for point in points[::-1]]
        data = NS(CenterCurve=Line(measured), Normal=normal, Dispose=lambda: disposed.append(1))
        ns["SS"] = NS(StructuralSectionErrorCode=NS(Success=0), StructuralSectionUtils=NS(
            GetStructuralElementDefinitionData=lambda doc, id_, out: (0, data)))
        actual, actual_angle = ns["member_geometry"](None, NS(Id=5), dict(points=points, angle_rad=angle))
        self.assertEqual(actual, points)
        self.assertEqual(actual_angle, angle)
        self.assertEqual(disposed, [1])

    def test_hollow_or_ishape_is_not_replaced_by_bounding_rectangle(self):
        ns = namespace()
        disposed = []
        for shape in ["StructuralSectionConcreteRectangle", "StructuralSectionRectangleHSS", "StructuralSectionIWideFlange"]:
            section = NS(Width=300, Height=500, GetType=lambda: NS(Name=shape), Dispose=lambda: disposed.append(shape))
            ns["SS"] = NS(StructuralSectionUtils=NS(GetStructuralSection=lambda doc, id_: section))
            if shape == "StructuralSectionConcreteRectangle":
                self.assertEqual(ns["rectangular_section"](None, NS(Id=1)), [300, 500])
            else:
                with self.assertRaisesRegex(BridgeError, "сплошное прямоугольное"):
                    ns["rectangular_section"](None, NS(Id=1))
        self.assertEqual(len(disposed), 3)

    def test_selected_beams_and_columns_do_not_cross_categories(self):
        ns = namespace()
        element = FamilyInstance()
        for structural, beam, column in [(1, True, False), (2, True, False), (3, False, True), (99, False, False)]:
            element.StructuralType = structural
            self.assertEqual(ns["is_member"](element, "beams"), beam)
            self.assertEqual(ns["is_member"](element, "columns"), column)
        self.assertFalse(ns["is_member"](object(), "beams"))

    def test_send_preserves_ids_skips_failed_member_and_keeps_new_member_level(self):
        ns = namespace()
        load_functions("revit_to_fem.py", {"send", "collect_revit_model"}, ns)
        reference = {"version": 1, "levels": [{"id": "1", "z_mm": 0}], "slabs": [], "walls": [], "holes": [],
                     "beams": [{"id": "8", "points": [[0, 0, 0], [1000, 0, 400]]}], "columns": []}
        beam, bad, new_column = NS(Id=8), NS(Id=9), NS(Id=10)
        elements = {"beams": [("8", beam, None), ("9", bad, None)],
                    "columns": [("revit:new", new_column, None)]}
        sent = []
        ns.update(
            open_session=lambda site, code: ("session", "scope"), fetch_model=lambda session: (7, reference),
            active_document=lambda: (NS(ProjectInformation=NS(UniqueId="document")), NS(Selection=NS(GetElementIds=lambda: []))), get_schema=lambda: None,
            candidates=lambda doc, records, selected, schema, scope, kind, klass: elements.get(kind, []),
            Levels=lambda reference, linked: NS(payload=lambda ids: [{"id": id_} for id_ in sorted(ids)]),
            error_detail=str, report=lambda message, warnings: (message, warnings),
            request_json=lambda session, payload: sent.append(payload) or {"change_id": "accepted"},
        )
        ns["DB"].Floor, ns["DB"].Wall, ns["DB"].Opening = type("Floor", (), {}), type("Wall", (), {}), type("Opening", (), {})
        def read(doc, element, model_id, levels, kind, previous):
            if element is bad:
                raise BridgeError("Профиль HSS не поддерживается")
            return dict(id=model_id, level_id="new-level" if element is new_column else "1", points=[[0, 0, 0], [1000, 0, 600]])
        ns["read_member"] = read
        message, warnings = ns["send"]("site", "code")
        self.assertEqual(sent[0]["revision"], 7)
        self.assertEqual([x["id"] for x in sent[0]["model"]["beams"]], ["8"])
        self.assertEqual([x["id"] for x in sent[0]["model"]["columns"]], ["revit:new"])
        self.assertEqual({x["id"] for x in sent[0]["model"]["levels"]}, {"1", "new-level"})
        self.assertIn("FEM 9", warnings[0])
        self.assertIn("колонн: 1", message)
        sent.clear()
        reference["_members_supported"] = False
        with self.assertRaisesRegex(BridgeError, "старую версию"):
            ns["send"]("site", "code")
        self.assertEqual(sent, [])

    def test_legacy_snapshot_and_malformed_member_collection(self):
        ns = namespace()
        load_functions("common.py", {"fetch_model"}, ns)
        for collection in [None, [], "bad"]:
            model = dict(version=1, levels=[], slabs=[], walls=[], holes=[])
            if collection is not None:
                model["beams"] = collection
            ns["request_json"] = lambda url: dict(revision=1, model=model)
            if collection == "bad":
                with self.assertRaises(BridgeError):
                    ns["fetch_model"]("session")
            else:
                _, returned = ns["fetch_model"]("session")
                self.assertEqual(returned["beams"], [])
                self.assertEqual(returned["columns"], [])
                self.assertFalse(returned["_members_supported"])


if __name__ == "__main__":
    unittest.main()
