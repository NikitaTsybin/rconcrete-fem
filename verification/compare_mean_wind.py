"""Run the user's original pure wind functions without importing Streamlit.

The FEM implementation integrates piecewise exactly; the source uses a 0.2 m
pressure grid. Low-height interpolation is independently checked against SP20
in Rust, because the older source keeps k constant below 10 m.
"""
import ast
import json
import math
from pathlib import Path
import re

import numpy as np

ROOT = Path(__file__).resolve().parents[1]
source = ROOT / "extra/wind_load/wind_load.py"
names = {"is_number", "return_ze", "return_k", "return_k_cons", "return_w0",
         "wind_load_arr", "integrate", "prepare_floors", "linear_dia", "wind_func"}
tree = ast.parse(source.read_text(encoding="utf-8-sig"))
module = ast.Module(body=[n for n in tree.body if isinstance(n, ast.FunctionDef) and n.name in names], type_ignores=[])
scope = {"math": math, "re": re, "np": np}
exec(compile(module, str(source), "exec"), scope)
_, levels = scope["prepare_floors"]("5.5, 3.6, 3#15, 4.2")
h = levels[-1]
results = []
for width, d in [(20., 20.), (40., 40.)]:
    z, w, _ = scope["wind_load_arr"](1, h, d, .2, "B", "I")
    points = np.array(list(zip(z, w)))
    f = lambda x: scope["wind_func"](x, points)
    bands = [(0. if i == 1 else (levels[i-1]+v)/2,
              h if i == len(levels)-1 else (v+levels[i+1])/2)
             for i, v in enumerate(levels) if i]
    q = [scope["integrate"](f, a, b, .2)*1.3 for a, b in bands]
    results.append({"d_m": d, "width_m": width, "q_norm_kn_m": q,
                    "force_design_kn": sum(q)*1.4*width})
out = ROOT / "target/wind-reference/python-oracle.json"
out.parent.mkdir(parents=True, exist_ok=True)
out.write_text(json.dumps({"levels_m": levels, "results": results}, indent=2), encoding="utf-8")
print(out)
print(json.dumps(results, indent=2))
