// Regenerate the server's allow-list from the reviewed desktop GPU picker.
import { readFileSync, writeFileSync } from 'node:fs';
const source = readFileSync(new URL('../../rust/src/gpu_models.rs', import.meta.url), 'utf8');
const names = [...source.matchAll(/^\s*"(NVIDIA [^"]+)",/gm)].map(m => m[1]);
if (!names.length || names.length !== new Set(names).size) throw Error('Missing or duplicate GPU names');
const list = '// Generated from rust/src/gpu_models.rs. Keep the two legacy alias IDs for old clients.\n'
  + 'export const gpuModels = new Set(' + JSON.stringify(names, null, 2) + ');\n';
writeFileSync(new URL('./gpu-models.mjs', import.meta.url), list, 'utf8');
console.log('Prepared %d GPU names.', names.length);
