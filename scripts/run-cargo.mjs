import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const cargoBin = path.join(os.homedir(), '.cargo', 'bin');
const extraPaths = [];
if (fs.existsSync(cargoBin)) {
  extraPaths.push(cargoBin);
}

// Auto-discover WinLibs mingw64/bin if installed via winget
const localAppData =
  process.env.LOCALAPPDATA || path.join(os.homedir(), 'AppData', 'Local');
const wingetPkgs = path.join(localAppData, 'Microsoft', 'WinGet', 'Packages');
if (fs.existsSync(wingetPkgs)) {
  for (const entry of fs.readdirSync(wingetPkgs)) {
    if (entry.startsWith('BrechtSanders.WinLibs')) {
      const candidate = path.join(wingetPkgs, entry, 'mingw64', 'bin');
      if (fs.existsSync(candidate)) {
        extraPaths.push(candidate);
        break;
      }
    }
  }
}

const env = {
  ...process.env,
  PATH: [...extraPaths, process.env.PATH || ''].filter(Boolean).join(path.delimiter),
};

const args = process.argv.slice(2);
const cargoExe = fs.existsSync(path.join(cargoBin, 'cargo.exe'))
  ? path.join(cargoBin, 'cargo.exe')
  : 'cargo';

const res = spawnSync(cargoExe, args, {
  stdio: 'inherit',
  env,
  shell: false,
});

process.exit(res.status ?? 1);
