"""Check cut resultants and export raw components and relative L2 comparisons."""
import csv, json, math, zipfile
from pathlib import Path

here = Path(__file__).resolve().parent
out = here.parents[1]/'reports'/'pylon-convergence'
with zipfile.ZipFile(out/'pylon.slab.zip') as z:
    model = json.loads(z.read('project.json'))
cs = {c['id']:c for c in model['contours']}
ids = [1017,1018,1052]
steps = [400,200,100,50]
methods = ['old','faces','direct','balanced','free-direct','free-balanced']
reference = {1:[10*(16-.335*1.135),0,0], 2:[40,-32,32]}
reference[3] = [x+y for x,y in zip(reference[1],reference[2])]
data = {}
stats = []
shapes = []
parts = {}
moments = []
near = {}
components = ['F','Mx','My','F1','F2','F3','F4','fullF','fullMx','fullMy']
def close(a,b):
    assert abs(a-b)<1.e-6,(a,b)
def export(name,headers,rows):
    with (out/name).open('w',encoding='utf-8-sig',newline='') as f:
        w=csv.writer(f,delimiter=';')
        w.writerow(headers)
        for row in rows:
            w.writerow([str(x).replace('.',',') if isinstance(x,float) else x for x in row])
for step in steps:
    for grid in ['fitted','free']:
        d=json.loads((out/f'{step}-{grid}.json').read_text(encoding='utf8'))
        assert d['step']==step and d['grid']==grid
        assert d['slab']['thickness_mm']==180 and d['wall']['thickness_mm']==200
        mesh=json.loads((out/f'mesh-{step}-{grid}.json').read_text(encoding='utf8'))
        nodes=mesh['points']
        wall_y=sorted(p[1] for p in nodes if abs(p[0]-3500)<1e-5 and 4999.999<p[1]<6000.001)
        assert len(wall_y)>1
        nfit=sum(any(math.dist(p,n)<1.e-4 for n in nodes)
                 for p in {tuple(q) for i in ids for q in cs[i]['points']})
        assert nfit==(8 if grid=='fitted' else 0)
        print(step,grid,d['nodes'],d['shells'],nfit,len(wall_y)-1)
        shapes.append([step,grid,d['nodes'],d['shells'],d['plan_quads'],d['plan_triangles'],
                       nfit,len(wall_y)-1,wall_y])
        # Paired triangles are only the display tessellation of a quad.
        quads=[q for q in mesh['quads'] if any(abs(x-3500)<850 and abs(y-5500)<1150 for x,y in q)]
        tris={frozenset(tuple(p) for p in tri) for tri in mesh['triangles']}
        for q in quads:
            for k in range(4):
                tris.discard(frozenset(tuple(p) for p in q if p!=q[k]))
        segments=set()
        for poly in quads + [list(t) for t in tris]:
            for a,b in zip(poly,poly[1:]+poly[:1]):
                segments.add(tuple(sorted((tuple(a),tuple(b)))))
        near[f'{step}-{grid}']=[[round(x-3500,4),round(y-5500,4),round(u-3500,4),round(v-5500,4)]
                                for (x,y),(u,v) in sorted(segments)]
        for case in d['results']:
            k=case['case']
            close(case['applied'],[160,40,200][k-1])
            close(case['balance'],0)
            for r in case['rows']:
                cid=r['id']
                assert not r['error'],(step,grid,cid,r['error'])
                edges=r['edges']
                assert len(edges)==4
                active=[e for e in edges if e['active']]
                assert len(active)==(4 if cid==1052 else 3)
                close(sum(e['force'] for e in active),r['f'])
                x,y=r['center']
                close(sum(e['mx_origin'] for e in active)+y*r['f']/1000,r['mx'])
                close(sum(e['my_origin'] for e in active)-x*r['f']/1000,r['my'])
                if r['method'] in ('shear','plate','couples'):
                    parts[k,step,grid,cid,r['method']]=[r['f'],r['mx'],r['my']]
                    continue
                name=('free-' if grid=='free' else '')+r['method']
                assert name in methods
                data[k,step,name,cid]=[r['f'],r['mx'],r['my']]+[
                    e['force'] if e['active'] else None for e in edges]+r['full']
assert len(data)==3*4*6*3
for (k,h,g,c,kind),v in parts.items():
    if k==3:
        for i,t in enumerate(v): close(t,parts[1,h,g,c,kind][i]+parts[2,h,g,c,kind][i])
    if kind=='plate': continue
    if kind=='couples':
        close(v[0],0)
        raw=data[k,h,'old',c]
        for i in [1,2]:
            moments.append([k,h,g,c,'old',components[i],raw[i]-v[i],v[i],raw[i],0,raw[i]])
    else:
        prefix='free-' if g=='free' else ''
        plate=parts[k,h,g,c,'plate']
        raw=data[k,h,prefix+'direct',c]
        bal=data[k,h,prefix+'balanced',c]
        close(plate[0],0)
        close(v[0],raw[0])
        for i in [1,2]:
            close(v[i]+plate[i],raw[i])
            moments.append([k,h,g,c,'section',components[i],v[i],plate[i],raw[i],bal[i]-raw[i],bal[i]])
assert len(moments)==216
export('moments.csv',['case','step_mm','mesh','cut','method','axis','force_arm','couples','sum','correction','corrected'],moments)
for (k,h,m,c),v in data.items():
    if c==1052 and m not in ('direct','free-direct'):
        for actual,expected in zip(v,reference[k]): close(actual,expected)
    if k==3:
        for i,t in enumerate(v):
            if t is not None: close(t,data[1,h,m,c][i]+data[2,h,m,c][i])
def vec(k,h,m,field):
    idx={'F':[0],'Mx':[1],'My':[2],'Fi':[3,4,5,6]}[field]
    return [data[k,h,m,c][i] for c in ids[:2] for i in idx if data[k,h,m,c][i] is not None]
def pct(u,v):
    return 100*math.dist(u,v)/math.hypot(*v) if math.hypot(*v)>1.e-6 else None
for k in [1,2,3]:
    for h in steps:
        for m in methods:
            for field in ['F','Mx','My','Fi']:
                a=vec(k,h,m,field)
                b=vec(k,h,'old',field)
                c=vec(k,h,m.replace('free-',''),field)
                old50=vec(k,50,'old',field)
                prev=vec(k,h*2,m,field) if h!=400 else None
                stats.append([k,h,m,field,pct(a,b),pct(a,c) if m.startswith('free-') else None,
                              pct(a,old50),pct(prev,a) if prev else None])
export('forces.csv',['case','step_mm','method','cut']+components, [list(key)+row for key,row in data.items()])
export('relative.csv',['case','step_mm','method','open_field','vs_old_h_pct','vs_same_method_fitted_h_pct',
                       'vs_old_50_pct','change_from_coarser_pct'],stats)
export('mesh.csv',['step_mm','mesh','nodes','shells','quads','triangles','matched_corners','wall_intervals','y_mm'],shapes)
with zipfile.ZipFile(out/'span'/'pylon.slab.zip') as z:
    span_model=json.loads(z.read('project.json'))
span_cs={c['id']:c for c in span_model['contours']}
ring=span_cs[1053]['points']
area=abs(sum(x*v-u*y for (x,y),(u,v) in zip(ring,ring[1:]+ring[:1])))/2e6
q=span_cs[59]['load']['magnitude']['value']
close(area,1.)
close(q,10.)
assert max(x for x,y in ring)<min(x for i in [304,120] for x,y in span_cs[i]['points'])
span=[]
for h in steps:
    for grid in ['fitted','free']:
        key=f'{h}-{grid}.json'
        mesh=json.loads((out/'span'/('mesh-'+key)).read_text())
        corners=sum(any(math.dist(p,n)<1.e-4 for n in mesh['points']) for p in ring)
        assert corners==(4 if grid=='fitted' else 0)
        if grid=='free':
            assert mesh==json.loads((out/('mesh-'+key)).read_text())
        d=json.loads((out/'span'/key).read_text(encoding='utf8'))
        for case in d['results']:
            k=case['case']
            close(case['balance'],0.)
            close(case['applied'],[160,40,200][k-1])
            ref=0. if k==2 else -q*area
            for row in case['rows']:
                m=('free-' if grid=='free' else '')+row['method']
                if m not in methods: continue
                assert row['id']==1053 and not row['error']
                vals=[e['force'] for e in row['edges'] if e['active']]
                assert len(vals)==4
                total=math.fsum(vals)
                close(total,row['f'])
                if not m.endswith('direct'):
                    close(total,ref)
                    close(row['mx'],0)
                    close(row['my'],0)
                span.append([k,h,m,*vals,total,ref,total-ref,row['mx'],row['my']])
assert len(span)==72
print('Span max balanced or legacy deviation',max(abs(r[9]) for r in span if not r[2].endswith('direct')))
export('span.csv',['case','step_mm','method','F1','F2','F3','F4','sum','ref','difference','Mx','My'],span)
doc=dict(data={'-'.join(map(str,key)):value for key,value in data.items()},stats=stats,moments=moments,
         span=span,
         cuts={i:[[x-3500,y-5500] for x,y in cs[i]['points']] for i in ids},
         mesh=shapes,lines=near,reference=reference,methods=methods)
print('Max global force residual',max(abs(c['balance']) for p in out.glob('[0-9]*.json')
      for c in json.loads(p.read_text(encoding='utf8'))['results']))
for h in steps:
    for m in methods:
        print(h,m,'closed',*[round(v,3) for v in data[3,h,m,1052][:3]],
              'open 1017',*[round(v,3) for v in data[3,h,m,1017][:6]],
              '1018',*[round(v,3) for v in data[3,h,m,1018][:3]])
if (here/'report.html').is_file():
    page=(here/'report.html').read_text(encoding='utf8')
    (out/'comparison.html').write_text(page.replace('/*DATA*/',json.dumps(doc,separators=(',',':'))),encoding='utf8')
