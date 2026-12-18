"""Compare the same FE solution with different interior continuations.
The fine fitted grid is a numerical comparator, not ground truth.
"""
from pathlib import Path
import csv, json, math, zipfile
from local_flux import Cell, integrate, lift, add, mul

root=Path(__file__).resolve().parents[2]/'reports'/'pylon-convergence'
out=root/'comparison'
out.mkdir(exist_ok=True)
records={}
counts={}
err=[]
data=[]
closed=[]
for series,path,steps in [('baseline',root/'local',[400,200,100,50]),
                          ('zone',root/'support-zone',[400,200]),
                          ('compact',root/'compact-zone',[400,200]),
                          ('short',root/'short-zone',[400,200]),
                          ('span',root/'span'/'local',[400,200,100,50])]:
    with zipfile.ZipFile(path/'pylon.slab.zip') as f:
        settings=json.loads(f.read('project.json'))['settings']
        assert settings['element_type']=='Mindlin'
    for j,h in enumerate(steps):
        for gi,grid in enumerate(['fitted','free']):
            fem=json.loads((path/f'{h}-{grid}.json').read_text(encoding='utf8'))
            counts[series,h,grid]=fem['nodes']
            values={}
            for k,case in enumerate(fem['results'],1):
                if k<3:
                    raw=json.loads((path/f'cells-{4*j+2*gi+k-1}.json').read_text())
                    assert len(raw)==fem['plan_quads']+fem['plan_triangles']
                    cells=[Cell(rec) for rec in raw]
                for ref in case['rows']:
                    if ref['method']!='balanced':continue
                    cid=ref['id']
                    ring=[mul(.001,e['ends'][0]) for e in ref['edges']]
                    active=[e['active'] for e in ref['edges']]
                    if k<3:
                        # Only cells in the bounding box can contribute.
                        bounds=[(min(x),max(x)) for x in zip(*ring)]
                        near=[c for c in cells if all(l<=b+1e-9 and a<=r+1e-9
                              for (a,b),(l,r) in zip(bounds,c.box))]
                    for method in ['fan','natural','quadratic']:
                        if k<3:
                            for c in near:
                                c.extension=method
                                c.__dict__.pop('field',None)
                            e=integrate(near,ring)
                        else:
                            e=[add(a,b) for a,b in zip(values[1,cid,method],values[2,cid,method])]
                        values[k,cid,method]=e
                        if grid=='fitted':
                            old=next(r for r in case['rows'] if r['id']==cid and r['method']=='old')
                            for a,b in zip(e,old['edges']):
                                diff=math.dist(a,[b['force'],b['mx_origin'],b['my_origin']])
                                assert diff<1e-6,(series,h,cid,method,diff)
                        v=lift(mul(-.001,ref['center']),add(*(a for a,on in zip(e,active) if on)))
                        if cid in (1052,1053):
                            expected=([-10.,0.,-10.] if cid==1053 else [156.19775,40.,196.19775])[k-1]
                            m=0. if cid==1053 or k==1 else 32.
                            assert math.dist(v,[expected,-m,m])<1.e-6
                            closed.append((cid,abs(v[0]-expected)))
                        records[series,h,grid,method,k,cid]=[*v,*[a[0] for a,on in zip(e,active) if on]]
                        data.append([series,h,grid,method,k,cid,fem['nodes'],*v,*[a[0] for a in e]])
            print('OK',series,h,grid,flush=True)
for series,h,grid in counts:
    if series=='span': continue
    for k in [1,2,3]:
        for method in (['fan'] if grid=='fitted' else ['fan','natural','quadratic']):
            def vec(key,ix):
                return [records[key+(k,c)][i] for c in (1017,1018) for i in ix]
            for field,ix in [('F',[0]),('Mx',[1]),('My',[2]),('Fi',[3,4,5])]:
                local=vec((series,h,grid,method),ix)
                def delta(key):
                    base=vec(key,ix)
                    if k==1 and field=='My':return None  # Symmetric pressure, expected My=0.
                    return 100*math.dist(local,base)/math.hypot(*base) if math.hypot(*base)>1e-6 else None
                err.append([series,h,grid,method,k,field,counts[series,h,grid],
                            delta(('baseline',h,'fitted','fan')),delta(('baseline',50,'fitted','fan')),
                            delta(('baseline',50,'free','fan')), math.dist(local,vec(('baseline',50,'fitted','fan'),ix))])
            if k==3:print(series,h,grid,method,'to old50',*[round(r[8],3) for r in err[-4:]])
for n,header,rows in [
    ('comparison.csv',['model','step','mesh','extension','case','field','nodes','vs_old_step_pct','vs_old50_pct','vs_free50_pct','absolute_norm_vs_old50'],err),
    ('values.csv',['model','step','mesh','extension','case','cut','nodes','F','Mx','My','F1','F2','F3','F4'],data)]:
    with (out/n).open('w',encoding='utf-8-sig',newline='') as f:
        w=csv.writer(f,delimiter=';')
        w.writerow(header)
        for row in rows:w.writerow([str(x).replace('.',',') if isinstance(x,float) else x for x in row])
print('Maximum abs. closure errors in kN:',[(cid,max(x for i,x in closed if i==cid)) for cid in (1052,1053)])
