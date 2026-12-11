// Executes the test-only fixture module with the standard WebAssembly runtime.
// No network access; proves the byte reader runs without WASI or file APIs.
import { readFile } from 'node:fs/promises';

const bytes = await readFile(process.argv[2]);
const module = await WebAssembly.compile(bytes);
const imports = WebAssembly.Module.imports(module);
if (imports.length !== 0) throw new Error(`Unexpected host imports: ${JSON.stringify(imports)}`);
const instance = await WebAssembly.instantiate(module, {});
const result = instance.exports.verify_fixture();
if (result !== 0) throw new Error(`DWG fixture verification failed: ${result}`);
console.log('WASM fixtures passed: exact LINE/counting POLYLINE XYZ/order; R2000/R2007/R2018 geometry/tables/INSUNITS/BLOCK+INSERT; R2007 RS/LZ/CRC64; strict CP1251; no host imports.');
