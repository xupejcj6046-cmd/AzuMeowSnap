import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import ts from 'typescript';

// AzuMeowSnap only announces updates: the transport asks the native checker and
// never downloads or installs anything. These tests run the real module with a
// fake invoke, so no network or installer is touched.
function harness(reply) {
  const calls = [];
  const source = ts.transpileModule(readFileSync(new URL('../src/settings/resumableUpdater.ts', import.meta.url), 'utf8'), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText;
  const modules = {
    '@tauri-apps/api/core': {
      invoke: async (command, args) => {
        calls.push({ command, args });
        if (command === 'azu_check_update') return typeof reply === 'function' ? reply() : reply;
        throw new Error(`unexpected command ${command}`);
      },
    },
  };
  const module = { exports: {} };
  new Function('require', 'module', 'exports', source)(name => {
    if (!(name in modules)) throw new Error(`unexpected import ${name}`);
    return modules[name];
  }, module, module.exports);
  return { check: module.exports.check, calls };
}

test('a newer release becomes an announcement with both version numbers', async () => {
  const h = harness({ currentVersion: '1.7.3-azusnap.1', latestVersion: 'v1.7.4-azusnap.2', hasUpdate: true });
  const update = await h.check({ timeout: 15000 });
  assert.ok(update);
  assert.equal(update.version, 'v1.7.4-azusnap.2');
  assert.equal(update.currentVersion, '1.7.3-azusnap.1');
  assert.equal(update.body, undefined);
  assert.deepEqual(h.calls, [{ command: 'azu_check_update', args: undefined }]);
  await update.close();
  assert.equal(h.calls.length, 1, 'closing an announcement calls nothing native');
});

test('no newer release, or no published release, announces nothing', async () => {
  for (const reply of [
    { currentVersion: '1.7.3-azusnap.1', latestVersion: 'v1.7.3-azusnap.1', hasUpdate: false },
    { currentVersion: '1.7.3-azusnap.1', latestVersion: null, hasUpdate: false },
  ]) {
    const h = harness(reply);
    assert.equal(await h.check({ timeout: 15000 }), null);
    assert.deepEqual(h.calls.map(call => call.command), ['azu_check_update']);
  }
});

test('download and install send the user to the Releases page and run no native command', async () => {
  const h = harness({ currentVersion: '1.7.3-azusnap.1', latestVersion: 'v1.7.4-azusnap.2', hasUpdate: true });
  const update = await h.check({ timeout: 15000 });
  const events = [];
  await assert.rejects(update.download(event => events.push(event)), /Download the update from the Releases page\./);
  await assert.rejects(update.install(), /Download the update from the Releases page\./);
  assert.deepEqual(events, []);
  assert.deepEqual(h.calls.map(call => call.command), ['azu_check_update']);
});

test('a checker failure reaches the settings view as a failed check', async () => {
  const h = harness(() => { throw new Error('GitHub unreachable'); });
  await assert.rejects(h.check({ timeout: 15000 }), /GitHub unreachable/);
});
