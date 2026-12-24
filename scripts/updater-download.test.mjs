import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import ts from 'typescript';

// AzuMeowSnap updates through the native azu-update commands. These tests run
// the real transport module with a fake invoke and Channel, so no network,
// download or installer is touched.
function harness(replies = {}) {
  const calls = [];
  const source = ts.transpileModule(readFileSync(new URL('../src/settings/resumableUpdater.ts', import.meta.url), 'utf8'), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText;
  class Channel { onmessage = () => {}; }
  const modules = {
    '@tauri-apps/api/core': {
      Channel,
      invoke: async (command, args) => {
        calls.push({ command, args });
        const reply = replies[command];
        if (reply === undefined) throw new Error(`unexpected command ${command}`);
        return typeof reply === 'function' ? reply(args) : reply;
      },
    },
  };
  const module = { exports: {} };
  new Function('require', 'module', 'exports', source)(name => {
    if (!(name in modules)) throw new Error(`unexpected import ${name}`);
    return modules[name];
  }, module, module.exports);
  return { ...module.exports, calls, commands: () => calls.map(call => call.command) };
}

const found = { currentVersion: '1.7.3-azusnap.1', latestVersion: '1.7.4-azusnap.2', hasUpdate: true, notes: 'Fixes', canInstall: true };

test('a newer release carries both versions, the signed notes and whether it installs here', async () => {
  const h = harness({ azu_check_update: found, azu_update_cancel: undefined });
  const update = await h.check({ timeout: 15000 });
  assert.ok(update);
  assert.equal(update.version, '1.7.4-azusnap.2');
  assert.equal(update.currentVersion, '1.7.3-azusnap.1');
  assert.equal(update.body, 'Fixes');
  assert.equal(update.canInstall, true);
  assert.deepEqual(h.commands(), ['azu_check_update'], 'checking downloads nothing');
});

test('no newer release, or no published release, announces nothing', async () => {
  for (const reply of [
    { currentVersion: '1.7.3-azusnap.1', latestVersion: '1.7.3-azusnap.1', hasUpdate: false, notes: null, canInstall: false },
    { currentVersion: '1.7.3-azusnap.1', latestVersion: null, hasUpdate: false },
  ]) {
    const h = harness({ azu_check_update: reply });
    assert.equal(await h.check({ timeout: 15000 }), null);
    assert.deepEqual(h.commands(), ['azu_check_update']);
  }
});

test('the download reports progress from the native side and finishes once', async () => {
  const h = harness({
    azu_check_update: found,
    azu_update_download: ({ onEvent }) => {
      onEvent.onmessage({ downloaded: 0, total: 300 });
      onEvent.onmessage({ downloaded: 100, total: 300 });
      onEvent.onmessage({ downloaded: 300, total: 300 });
    },
  });
  const update = await h.check({ timeout: 15000 });
  const events = [];
  await update.download(event => events.push(event));
  assert.deepEqual(events, [
    { event: 'Started', data: { downloaded: 0, contentLength: 300 } },
    { event: 'Progress', data: { chunkLength: 100 } },
    { event: 'Progress', data: { chunkLength: 200 } },
    { event: 'Finished' },
  ]);
  assert.deepEqual(h.commands(), ['azu_check_update', 'azu_update_download']);
});

test('a folder that cannot update itself becomes a ManualUpdateError; other failures stay errors', async () => {
  let reply = 'manual';
  const h = harness({ azu_check_update: found, azu_update_download: () => { throw reply; }, azu_update_install: () => { throw reply; } });
  const update = await h.check({ timeout: 15000 });
  await assert.rejects(update.download(() => {}), error => error.name === 'ManualUpdateError');
  await assert.rejects(update.install(), error => error.name === 'ManualUpdateError');
  reply = 'verify';
  await assert.rejects(update.download(() => {}), error => error.name === 'Error' && error.message === 'verify');
});

test('an update that cannot install here never calls the native download or install', async () => {
  const h = harness({ azu_check_update: { ...found, canInstall: false } });
  const update = await h.check({ timeout: 15000 });
  await assert.rejects(update.download(() => {}), error => error.name === 'ManualUpdateError');
  await assert.rejects(update.install(), error => error.name === 'ManualUpdateError');
  assert.deepEqual(h.commands(), ['azu_check_update']);
});

test('install, cancel, the start confirmation and the rolled-back notice use their own commands', async () => {
  const h = harness({
    azu_check_update: found, azu_update_install: null, azu_update_cancel: null,
    azu_update_confirm: null, azu_update_notice: { version: '1.7.4-azusnap.2', reason: 'start' },
  });
  const update = await h.check({ timeout: 15000 });
  await update.install();
  await update.close();
  await h.confirmStarted();
  assert.deepEqual(await h.takeRolledBackNotice(), { version: '1.7.4-azusnap.2', reason: 'start' });
  assert.deepEqual(h.commands(), ['azu_check_update', 'azu_update_install', 'azu_update_cancel', 'azu_update_confirm', 'azu_update_notice']);
});

test('a checker failure reaches the settings view as a failed check', async () => {
  const h = harness({ azu_check_update: () => { throw new Error('GitHub unreachable'); } });
  await assert.rejects(h.check({ timeout: 15000 }), /GitHub unreachable/);
});
