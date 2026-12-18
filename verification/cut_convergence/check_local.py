"""Compare local flux integration with previously measured FEM results."""
import math
import json
import csv
from pathlib import Path
from local_flux import Cell, integrate, lift, add, mul, sub

root=Path(__file__).resolve().parents[2]/'reports'/'pylon-convergence'
rows=[]
stats=[]
all_values={}
for span in [False,True]:
    folder=root/'span' if span else root
    for j,h in enumerate([400,200,100,50]):
        for gi,grid in enumerate(['fitted','free']):
            name=f'{h}-{grid}.json'
            result=json.loads((folder/'local'/name).read_text(encoding='utf8'))
            previous=json.loads((folder/name).read_text(encoding='utf8'))
            assert result['nodes']==previous['nodes']
            values={}
            for k,case in enumerate(result['results'],1):
                inputs={r['id']:r for r in case['rows'] if r['method']=='balanced'}
                if k<3:
                    raw=json.loads((folder/'local'/f'cells-{4*j+2*gi+k-1}.json').read_text())
                    assert len(raw)==result['plan_quads']+result['plan_triangles']
                    cells=[Cell(rec) for rec in raw]
                for cid,ref in inputs.items():
                    ref0=next(r for r in previous['results'][k-1]['rows'] if r['id']==cid and r['method']=='balanced')
                    assert math.dist([e['force'] for e in ref0['edges']],[e['force'] for e in ref['edges']])<1e-6
                    ring=[mul(.001,e['ends'][0]) for e in ref['edges']]
                    if k<3:
                        edges=integrate(cells,ring)
                    else:
                        edges=[add(a,b) for a,b in zip(values[1,cid],values[2,cid])]
                    values[k,cid]=edges
                    active=[e['active'] for e in ref['edges']]
                    force=add(*(v for v,en in zip(edges,active) if en))
                    center=mul(.001,ref['center'])
                    v=lift(mul(-1.,center),force)
                    full=add(*edges)
                    if grid=='fitted':
                        old=next(r for r in case['rows'] if r['id']==cid and r['method']=='old')
                        for e,a in zip(old['edges'],edges):
                            assert math.dist([e['force'],e['mx_origin'],e['my_origin']],a)<1e-6,(cid,e,a)
                    if cid in (1052,1053):
                        expected=([-10.,0.,-10.] if span else [156.19775,40.,196.19775])[k-1]
                        lever=0 if span or k==1 else 32.
                        assert math.dist(v,(expected,-lever,lever))<1.e-6,(cid,h,k,v)
                    if cid in (1017,1018) and grid=='free':
                        assert math.dist([full[0]],ref['full'][:1])<1.e-6,(cid,h,k,full,ref['full'])
                    def flatten(a,b):
                        return [*a,*[x for x,en in zip(b,active) if en]]
                    all_values[h,k,cid,grid]=flatten(v,[x[0] for x in edges])
                    all_values[h,k,cid,grid+'-balance']=flatten([ref['f'],ref['mx'],ref['my']],[e['force'] for e in ref['edges']])
                    rows.append([h,k,cid,grid,*v,*[e[0] for e in edges],full[0]])
            print('OK',folder.name,h,grid, flush=True)

def pct(a,b):
    return 100*math.dist(a,b)/math.hypot(*b) if math.hypot(*b)>1.e-6 else None

for k in [1,2,3]:
    for h in [400,200,100,50]:
        for field,indices in [('F',[0]),('Mx',[1]),('My',[2]),('Fi',[3,4,5])]:
            def vec(g,s=h):
                return [all_values[s,k,c,g][i] for c in (1017,1018) for i in indices]
            old=vec('fitted')
            local=vec('free')
            bal=vec('free-balance')
            stats.append([h,k,field,pct(local,old),pct(bal,old),
                          pct(vec('free',h*2),local) if h<400 else None,
                          pct(vec('fitted',h*2),old) if h<400 else None])
            if k==3:
                print(h,field,*[round(x,3) if x!=None else '-' for x in stats[-1][3:]])
for path,headers,body in [
 ('local.csv',['h','case','cut','grid','F','Mx','My','F1','F2','F3','F4','full'],rows),
 ('local_pct.csv',['h','case','field','local_vs_old','balance_vs_old','local_refinement','old_refinement'],stats)]:
    with (root/path).open('w',encoding='utf-8-sig',newline='') as f:
        w=csv.writer(f,delimiter=';')
        w.writerow(headers)
        for row in body:
            w.writerow([str(x).replace('.',',') if isinstance(x,float) else x for x in row])
