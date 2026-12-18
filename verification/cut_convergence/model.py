"""Extract only the pilot geometry and material constants, then prescribe test loads."""
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED
import json, sys

out = Path(__file__).resolve().parents[2]/'reports'/'pylon-convergence'
out.mkdir(exist_ok=True, parents=True)
with ZipFile(sys.argv[1]) as f:
    original = json.loads(f.read('project.json'))
s = {k:original[k] for k in ['format','version','settings','scales']}
t = s['settings']
t.update(mesh_size=400., fit=True, by_combinations=True, active_combination=1, active_load=1,
         variant='Design',show_results=False,show_loads=False,calculate_effective_lengths=False,
         calculate_frequencies=False,contour_locks=[False]*3)
t['camera']['center']=[3500.,5500.]
t['selection_filter']=[True]*len(t['selection_filter'])
for k in t:
    if k.endswith('_locked'): t[k]=False
for k in ['nonlinear_options','buckling_options']: t[k]['enabled']=False
support=t['support_height']
support.update(enabled=True,direction='Down',height_mm=3000.,columns={},beams={},
               materials={'304':support['materials']['304']},independent_cuts=False)
cs={c['id']:c for c in original['contours']}
cs[270]['points']=[[1500.,3500.],[5500.,3500.],[5500.,7500.],[1500.,7500.]]
cs[1052]['parent']=270
cs[304]['calculate_effective_length']=False
cs[59]['points']=cs[270]['points']
cs[120]['points']=[[4300.,6300.]]
for i,num,value in [(59,1,10.),(120,2,40.)]:
    cs[i]['load'].update(case_id=num,magnitude=dict(value=value,units='KiloNewton'))
s.update(version=1, contours=[cs[k] for k in [270,304,59,120,1017,1018,1052]],
         materials={'270':original['materials']['270']},layers={},drawing=None,
         cases=[dict(id=i,name=name,kind='LongTerm',gamma_f=1.,gamma_l=1.) for i,name in
                [(1,'Площадная 10 кН/м²'),(2,'Внецентренная 40 кН')]],
         combinations=[dict(id=1,name='Давление и внецентренная сила',coefficients={'1':1.,'2':1.})])
with ZipFile(out/'pylon.slab.zip','w',compression=ZIP_DEFLATED) as z:
    z.writestr('project.json',json.dumps(s,ensure_ascii=False,allow_nan=False))
