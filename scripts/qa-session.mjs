// Launch only disposable profiles. Confirm the restored session by navigating
// again and checking the new history, not by rereading a stale session file.
import assert from 'node:assert/strict';
import { execFileSync, spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

const [app, version] = process.argv.slice(2);
const root = mkdtempSync(path.join(os.tmpdir(), 'explorie-session-'));
const env = { ...process.env, EXPLORIE_TEST_CONFIG_DIR: path.join(root, 'profile') };
const options = { env, cwd: root, stdio: 'inherit' };
const profile = env.EXPLORIE_TEST_CONFIG_DIR;
const registry = path.join(profile, 'plugins', 'registry.json');
const read = file => JSON.parse(readFileSync(file, 'utf8'));
const ids = ['git', 'obsidian', 'syncthing'];
const folders = ['First', 'Second folder', 'After restart'].map(part => path.join(root, part));
let child;

async function until(label, condition) {
  for (let i = 0; i < 100; i++) {
    assert(child.exitCode === null && child.signalCode === null, 'Packaged app exited unexpectedly');
    try {
      if (condition()) return;
    } catch (error) {
      if (error.code !== 'ENOENT') throw error;
    }
    await delay(200);
  }
  throw new Error(`Timed out waiting for ${label}`);
}

async function stop() {
  if (child?.pid && child.exitCode === null && child.signalCode === null) {
    const exited = once(child, 'exit');
    child.kill('SIGKILL');
    await exited;
  }
}

async function launch(...args) {
  child = spawn(app, args, options);
  await once(child, 'spawn');
  await until('recovery marker', () => read(path.join(profile, 'runtime-dirty-v1.json')).pid === child.pid);
}

async function navigate(target, previous) {
  if (previous) execFileSync(app, [target], { ...options, timeout: 15000 });
  await until(target, () => {
    const tab = read(path.join(profile, 'session-v1.json')).tabs[0];
    return tab.path === target && (!previous || tab.back.includes(previous));
  });
}

try {
  for (const folder of folders) mkdirSync(folder);
  execFileSync('git', ['init', '-q', folders[1]], options);
  await launch(folders[0]);
  await navigate(folders[0]);
  await navigate(folders[1], folders[0]);
  await stop();
  const plugins = read(registry);
  assert.deepEqual(Object.keys(plugins.installed).sort(), ids);
  for (const plugin of Object.values(plugins.installed)) {
    assert.equal(plugin.manifest.version, version);
    assert.equal(plugin.preferences.enabled, false);
    plugin.preferences.enabled = true;
  }
  writeFileSync(registry, JSON.stringify(plugins));
  await launch();
  writeFileSync(path.join(folders[1], 'changed.txt'), 'Disposable change');
  await until('all three bundled integration processes', () => {
    const processes = process.platform === 'win32'
      ? execFileSync('pwsh', ['-NoProfile', '-Command',
        `Get-CimInstance Win32_Process -Filter "ParentProcessId=${child.pid}" | Select-Object -ExpandProperty Name`], { encoding: 'utf8' })
      : execFileSync('ps', ['-axww', '-o', 'ppid=,comm='], { encoding: 'utf8' })
        .split('\n').filter(line => line.trimStart().startsWith(child.pid + ' ')).join('\n');
    return ids.every(id => processes.includes('explorie-plugin-' + id));
  });
  await navigate(folders[2], folders[1]);
  for (const id of ids) assert.equal(read(registry).installed[id].preferences.enabled, true);
  console.log('Packaged session restored after forced exit. Folder forwarding and bundled plugin startup passed.');
} finally {
  await stop();
  rmSync(root, { recursive: true, force: true });
}
