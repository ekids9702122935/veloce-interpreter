import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const binPath = path.resolve('engine/target/x86_64-pc-windows-gnu/debug/engine.exe');
if (!fs.existsSync(binPath)) {
  console.error('Missing engine binary:', binPath);
  process.exit(1);
}

const proc = spawn(binPath, ['--port', '0'], {
  stdio: ['pipe', 'pipe', 'pipe'],
  windowsHide: true,
});

let buf = '';
const timeout = setTimeout(() => {
  console.error('Smoke test timed out');
  proc.kill();
  process.exit(1);
}, 15_000);

proc.stderr.on('data', (d) => process.stderr.write(`[engine-err] ${d}`));

proc.stdout.on('data', (chunk) => {
  buf += chunk.toString('utf8');
  const m = /ENGINE_READY port=(\d+)/.exec(buf);
  if (m) {
    const port = Number(m[1]);
    console.log('Engine ready on port:', port);
    const ws = new WebSocket(`ws://127.0.0.1:${port}`);
    let gotDevices = false;

    ws.onopen = () => {
      ws.send(JSON.stringify({ type: 'get_devices' }));
    };

    ws.onmessage = (ev) => {
      const msg = JSON.parse(String(ev.data));
      if (msg.type === 'devices_list' && !gotDevices) {
        gotDevices = true;
        console.log(
          `Devices OK: inputs=${msg.inputs.length}, outputs=${msg.outputs.length}, vb_cable_detected=${msg.vb_cable_detected}`,
        );
        clearTimeout(timeout);
        ws.close();
        proc.kill();
        process.exit(0);
      }
    };

    ws.onerror = (err) => {
      console.error('WebSocket error:', err);
      clearTimeout(timeout);
      proc.kill();
      process.exit(1);
    };
  }
});
