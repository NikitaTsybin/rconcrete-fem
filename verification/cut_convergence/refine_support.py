"""Separate MIT comparison. Run with a previously built --local probe."""
from pathlib import Path
import json, os, subprocess, sys, zipfile

base=Path(__file__).resolve().parents[2]/'reports'/'pylon-convergence'
compact='--compact' in sys.argv[2:]
short='--short' in sys.argv[2:]
dest=base/('compact-zone' if compact else 'short-zone' if short else 'support-zone')
dest.mkdir(exist_ok=True)
with zipfile.ZipFile(base/'pylon.slab.zip') as f:
    model=json.loads(f.read('project.json'))
wall=next(c for c in model['contours'] if c['id']==304)
# One test zone based on support geometry only. No reference to a cut.
wall['mesh_size_mm']=0. if compact else 100.
x,y=zip(*wall['points'])
pad=400 if compact or short else 600
left,right=min(x)-pad,max(x)+pad
bottom,top=min(y)-pad,max(y)+pad
model['contours'].append(dict(id=1070,kind='MeshRegion',parent=270,support_open=False,load=None,
    points=[[left,bottom],[right,bottom],[right,top],[left,top]],
    refinement=dict(name='Сгущение у пилона',size=100.),curves=[]))
with zipfile.ZipFile(dest/'pylon.slab.zip','w',compression=zipfile.ZIP_DEFLATED) as f:
    f.writestr('project.json',json.dumps(model,ensure_ascii=False,allow_nan=False))
exe=Path(sys.argv[1]).resolve(strict=True)
subprocess.run([str(exe),'cut_refinement_probe','--ignored','--nocapture','--test-threads=1'],
    env=dict(os.environ,CUT_DIR=str(dest),RUST_MIN_STACK='16777216'),check=True)
