import { spawn, type ChildProcessWithoutNullStreams } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

export class RustSidecar {
  private proc: ChildProcessWithoutNullStreams | null = null;
  private wsPort: number | null = null;

  private resolveEngineBinary(): string {
    const prodPath = path.join(process.resourcesPath ?? '', 'engine.exe');
    if (fs.existsSync(prodPath)) return prodPath;

    const devCandidates = [
      path.resolve(
        process.cwd(),
        '../engine/target/x86_64-pc-windows-gnu/debug/engine.exe',
      ),
      path.resolve(
        process.cwd(),
        '../engine/target/x86_64-pc-windows-gnu/release/engine.exe',
      ),
      path.resolve(
        __dirname,
        '../../engine/target/x86_64-pc-windows-gnu/debug/engine.exe',
      ),
    ];
    const found = devCandidates.find((p) => fs.existsSync(p));
    if (!found) {
      throw new Error(
        `找不到 Rust 音訊核心 (engine.exe)。請先執行 npm run build:engine。\n搜尋路徑:\n${devCandidates.join('\n')}`,
      );
    }
    return found;
  }

  async start(): Promise<string> {
    if (this.wsPort !== null && this.proc && !this.proc.killed) {
      return `ws://127.0.0.1:${this.wsPort}`;
    }

    const binPath = this.resolveEngineBinary();

    return new Promise<string>((resolve, reject) => {
      const child = spawn(binPath, ['--port', '0'], {
        stdio: ['pipe', 'pipe', 'pipe'],
        windowsHide: true,
      });
      this.proc = child;

      let settled = false;
      let stdoutBuf = '';

      const timer = setTimeout(() => {
        if (!settled) {
          settled = true;
          reject(new Error('Rust engine startup timed out'));
        }
      }, 15_000);

      child.stdout.on('data', (chunk: Buffer) => {
        stdoutBuf += chunk.toString('utf8');
        const lines = stdoutBuf.split(/\r?\n/);
        stdoutBuf = lines.pop() ?? '';
        for (const line of lines) {
          const match = /^ENGINE_READY port=(\d+)$/.exec(line.trim());
          if (match && !settled) {
            settled = true;
            clearTimeout(timer);
            this.wsPort = Number(match[1]);
            resolve(`ws://127.0.0.1:${this.wsPort}`);
          }
        }
      });

      child.stderr.on('data', (chunk: Buffer) => {
        console.log('[engine]', chunk.toString('utf8').trimEnd());
      });

      child.on('exit', (code) => {
        this.wsPort = null;
        this.proc = null;
        if (!settled) {
          settled = true;
          clearTimeout(timer);
          reject(new Error(`Rust engine exited prematurely with code ${code}`));
        }
      });

      child.on('error', (err) => {
        if (!settled) {
          settled = true;
          clearTimeout(timer);
          reject(err);
        }
      });
    });
  }

  getWsUrl(): string | null {
    return this.wsPort !== null ? `ws://127.0.0.1:${this.wsPort}` : null;
  }

  stop(): void {
    if (this.proc && !this.proc.killed) {
      this.proc.kill();
      this.proc = null;
      this.wsPort = null;
    }
  }
}
