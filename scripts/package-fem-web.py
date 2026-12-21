from pathlib import Path
import zipfile
import sys
import json
import shutil
root=Path(__file__).resolve().parents[1]
parallel='--no-parallel' not in sys.argv and (root/'fem_web/pkg_parallel/slab_contours_web_bg.wasm').exists()
manifest=root/'fem_web/solver_build.json'
manifest.write_text(json.dumps({'parallel':parallel}),encoding='utf-8')
files=[root/'fem_web/index.html',root/'fem_web/icon.png',root/'fem_web/reinforcement_worker.js',root/'fem_web/solver_worker.js',root/'fem_web/pdf_worker.js',root/'fem_web/lir_worker.js',manifest]+list((root/'fem_web/pkg').rglob('*'))
files.append(root/'fem_web/graphics_diagnostics.js')
if parallel: files+=list((root/'fem_web/pkg_parallel').rglob('*'))
files=[p for p in files if p.is_file() and p.suffix in ('.html','.png','.js','.wasm','.json')]
assert any(p.suffix=='.wasm' for p in files)
dist = root / 'dist'
dist.mkdir(exist_ok=True)
web_zip = dist / 'slab_contours_web.zip'
with zipfile.ZipFile(web_zip,'w',zipfile.ZIP_DEFLATED) as z:
    for p in files:z.write(p,p.relative_to(root/'fem_web'))
    for name in ('LICENSE', 'THIRD_PARTY_MESHING.txt'):
        z.write(root / name, name)
    for group in ('meshing', 'pdf', 'dwg'):
        for p in sorted((root / 'licenses' / group).rglob('*')):
            if p.is_file():
                z.write(p, p.relative_to(root))
print(web_zip)

if '--with-mcp' in sys.argv:
    mcp_zip = dist / 'rconcrete_fem_mcp.zip'
    with zipfile.ZipFile(mcp_zip, 'w', zipfile.ZIP_DEFLATED) as archive:
        for filename in ('relay.py', 'tools.json'):
            archive.write(root / 'integrations/fem_mcp' / filename, filename)
        for filename in ('MCP.md', 'LICENSE'):
            archive.write(root / filename, filename)
    print(mcp_zip)

if '--with-revit' not in sys.argv:
    sys.exit(0)

bridge = root / 'integrations/revit_bridge'
dynamo = root / 'integrations/dynamo'
bundle = dist / 'rconcrete_fem_web_revit_server.zip'
with zipfile.ZipFile(bundle, 'w', zipfile.ZIP_DEFLATED) as archive:
    archive.write(bridge / 'DEPLOY.md', 'DEPLOY.md')
    for filename in ('server.py', 'nginx.conf.example'):
        archive.write(bridge / filename, f'relay/{filename}')
    for filename in ('README.md', 'Revit_FEM_Exchange.dyn'):
        archive.write(dynamo / filename, f'dynamo/{filename}')
    with web_zip.open('rb') as source, archive.open(web_zip.name, 'w', force_zip64=True) as stored:
        shutil.copyfileobj(source, stored)
print(bundle)
