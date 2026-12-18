"""Build a private test binary from a temporary copy of plan_trace."""
from pathlib import Path
import os, shutil, subprocess, tempfile, sys

here = Path(__file__).resolve().parent
root = here.parents[1]
src = (root / 'src').resolve()
env = dict(os.environ, CUT_DIR=str(root/'reports'/'pylon-convergence'),
           RUST_MIN_STACK='16777216', CARGO_BUILD_JOBS='2')
binary = src/'bin'/'cut_refinement_probe.rs'
if '--span' in sys.argv[1:]:
    env['CUT_DIR']=str(Path(env['CUT_DIR'])/'span')
local = '--local' in sys.argv[1:]
if local:
    source = Path(env['CUT_DIR'])
    dest = source/'local'
    dest.mkdir(exist_ok=True)
    shutil.copyfile(source/'pylon.slab.zip',dest/'pylon.slab.zip')
    env['CUT_DIR'] = str(dest)
assert (Path(env['CUT_DIR'])/'pylon.slab.zip').is_file()
assert not binary.exists()

def edit(rel, old, new, n=1):
    path = work / rel
    s = path.read_text(encoding='utf8')
    assert s.count(old) == n, (rel, old, s.count(old))
    path.write_text(s.replace(old,new),encoding='utf8')

with tempfile.TemporaryDirectory(prefix='study_pylon_',dir=src) as tmp:
    work = Path(tmp).resolve()
    assert work.parent == src and work.name.startswith('study_pylon_')
    shutil.copytree(src/'plan_trace', work, dirs_exist_ok=True)
    # Only the probe accepts a 50 mm global step. Project - 400 mm on disk.
    for f,s in [('meshing.rs','size'),('fem/wall_mesh.rs','step'),
                ('building_mesh.rs','step'),('building_mesh.rs','requested')]:
        edit(f, '|| '+s+' < 100. {','|| '+s+' < 50. {')
    edit('fem/mod.rs','|| step < 100. {','|| step < 50. {',2)
    edit('fem/mod.rs','|| mesh_step_mm < 100. {','|| mesh_step_mm < 50. {')
    # On fitted meshes sample both collectors in the SAME FE visit, using
    # precisely the same load trace, displacements, quadrature and geometry.
    f='fem/cut_forces.rs'
    edit(f,'record_points: independent && enabled,','record_points: enabled,')
    edit(f,'free: independent.then(|| free_cuts::Cuts::new(all)),','free: Some(free_cuts::Cuts::new(all)),')
    edit(f,'''        if let Some(free) = &mut self.free {
            free.start(index, poly, actions);
            return;
        }
        let actions: Vec<_> = actions.into_iter().collect();''',
         '''        let actions: Vec<_> = actions.into_iter().collect();
        self.free.as_mut().unwrap().start(index, poly, actions.iter().copied());
        if self.regions.is_empty() { return; }''')
    edit(f,'''            free.integrate(&mut sample, kirchhoff);
            return;''','''            free.integrate(&mut sample, kirchhoff);
            if self.regions.is_empty() { return; }''')
    edit(f,'''        if let Some(free) = self.free.take() {
            return free.finish();
        }''','''        let independent = self.free.take().unwrap().finish();
        if self.regions.is_empty() {return independent;}''')
    edit(f,'''                (id, r)
            })
            .collect()''','''                (id, r)
            })
            .chain(independent.into_iter().map(|(id,r)| (id+100000,r)))
            .collect()''')
    # Preserve the nodal couples before adding the force lever arms.
    edit(f, 'let independent = self.free.take().unwrap().finish();',
        'let mut independent = self.free.take().unwrap().finish();')
    edit(f, 'r.direct_edges = r.edge_forces.clone();\n                for edge',
         'let mut couples = r.clone();\n                r.direct_edges = r.edge_forces.clone();\n                for edge')
    edit(f, 'r.edge_forces[edge_index].mx_origin += v[1] - p[1] * v[0] / 1000.;',
        '''couples.edge_forces[edge_index].mx_origin += v[1];
                            couples.edge_forces[edge_index].my_origin += v[2];
                            r.edge_forces[edge_index].mx_origin += v[1] - p[1] * v[0] / 1000.;''',2)
    edit(f, 'r.patch_edges = r.edge_forces.clone();\n                r.sum_active_edges();',
        '''couples.patch_edges = couples.edge_forces.clone();
                couples.sum_active_edges();
                independent.insert(*id+600000,couples);
                r.patch_edges = r.edge_forces.clone();
                r.sum_active_edges();''')
    # Extra traces evaluate exactly the same Gauss points with either M
    # or Q suppressed. Keep these diagnostic components uncorrected.
    f='fem/free_cuts.rs'
    edit(f, 'for c in all.iter().filter(|c| is_cut(c)) {', '''let mut traces = Vec::new();
        for c in all.iter().filter(|c| is_cut(c)) {
            assert!(c.id < 100000);
            for offset in [0,200000,400000] {
                let mut tmp = c.clone();
                tmp.id += offset;
                traces.push(tmp);
            }
        }
        for c in &traces {''')
    edit(f, 'let value = line_forces::segment(p, q, self.sign, sample, kirchhoff)?;',
        '''let value = if self.id >= 400000 {
                    line_forces::segment(p,q,self.sign,&mut |x| sample(x).map(|(m,_)|(m,[0.;2])),kirchhoff)?
                } else if self.id >= 200000 {
                    line_forces::segment(p,q,self.sign,&mut |x| sample(x).map(|(_,v)|([0.;3],v)),kirchhoff)?
                } else {
                    line_forces::segment(p,q,self.sign,sample,kirchhoff)?
                };''')
    edit(f,'r.patch_edges = r.direct_edges.clone();','''if self.id >= 200000 { residual = [0.;3]; }
        r.patch_edges = r.direct_edges.clone();''')
    if local:
        f='fem/cut_forces.rs'
        edit(f,'if self.regions.is_empty() { return; }','',2)
        edit(f,'if self.regions.is_empty() {return independent;}',
             (here/'dump.rs').read_text(encoding='utf8')+'\n        if self.regions.is_empty() {return independent;}')
    with (work/'project_ui.rs').open('a',encoding='utf8') as stream:
        stream.write('\n'+(here/'study.rs').read_text(encoding='utf8'))
    with binary.open('x',encoding='utf8') as stream:
        stream.write(f'#[path="../{work.name}/mod.rs"] mod plan_trace;\nfn main() {{}}\n')
    try:
        subprocess.run(['cargo','test','--offline','--locked','--config',
                        'profile.test.package.mini_fem.debug=0','--config',
                        'profile.test.package.mini_fem.incremental=false','--bin',binary.stem,
                        'cut_refinement_probe','--','--ignored','--nocapture','--test-threads=1'],
                       cwd=root, env=env, check=True)
    finally:
        binary.unlink()
