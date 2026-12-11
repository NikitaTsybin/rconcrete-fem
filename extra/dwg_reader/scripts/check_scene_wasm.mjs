import {readFile} from 'node:fs/promises';
const module=await WebAssembly.compile(await readFile(process.argv[2]));
const imports=WebAssembly.Module.imports(module);
if(imports.length)throw new Error('Unexpected host imports: '+JSON.stringify(imports));
const instance=await WebAssembly.instantiate(module,{});
const result=instance.exports.verify_fixture();
if(result!==0)throw new Error('DWG scene verification failed: '+result);
console.log('WASM single-pass scene passed:100 TEXT/MTEXT,five versions,exact ELLIPSE points,HATCH topology,stored pattern clipping,INSERT registry,Unicode;host imports0.');
