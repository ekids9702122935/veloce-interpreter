import * as esbuild from 'esbuild';
import fs from 'node:fs';
import path from 'node:path';

const outDir = path.resolve('dist-electron');
fs.mkdirSync(outDir, { recursive: true });

await esbuild.build({
  entryPoints: ['electron/main.ts', 'electron/preload.ts'],
  outdir: outDir,
  bundle: true,
  platform: 'node',
  target: 'node20',
  format: 'cjs',
  outExtension: { '.js': '.cjs' },
  external: ['electron', 'sql.js', 'pdf-parse'],
  sourcemap: true,
});

// Copy sql-wasm.wasm next to dist-electron for reliable resolution in dev & prod
const wasmSrc = path.resolve('node_modules/sql.js/dist/sql-wasm.wasm');
const wasmDst = path.join(outDir, 'sql-wasm.wasm');
if (fs.existsSync(wasmSrc)) {
  fs.copyFileSync(wasmSrc, wasmDst);
}

console.log('Electron main & preload bundled to dist-electron/');
