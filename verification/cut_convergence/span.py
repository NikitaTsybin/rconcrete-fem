"""Move the only control line into the unsupported part of the same slab."""
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED
import json

base = Path(__file__).resolve().parents[2]/'reports'/'pylon-convergence'
out = base/'span'
out.mkdir(exist_ok=True)
with ZipFile(base/'pylon.slab.zip') as f:
    model=json.loads(f.read('project.json'))
cut=next(c for c in model['contours'] if c['id']==1052)
cut.update(id=1053,points=[[1907.5,5857.5],[1907.5,4857.5],[2907.5,4857.5],[2907.5,5857.5]],
           refinement=dict(name='Проверка qA в пролёте',size=400.))
model['contours']=[c for c in model['contours'] if c['kind']!='Punching']+[cut]
with ZipFile(out/'pylon.slab.zip','w',compression=ZIP_DEFLATED) as f:
    f.writestr('project.json',json.dumps(model,ensure_ascii=False,allow_nan=False))
