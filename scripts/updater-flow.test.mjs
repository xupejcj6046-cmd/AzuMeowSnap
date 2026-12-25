import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const read = (path) => readFileSync(resolve(root, path), "utf8");

test("Windows updates go through the series azu-update commands, not the Tauri updater", () => {
  // AzuMeowSnap: one-click update shared by the series (signed list, same key
  // and release script as the other programs). The Tauri updater, which still
  // trusted the upstream author's key, is gone.
  const settings = read("src/settings/SettingsView.tsx");
  const transport = read("src/settings/resumableUpdater.ts");
  const checker = read("src-tauri/src/azu_update_check.rs");
  const updates = read("src-tauri/src/updates.rs");
  const lib = read("src-tauri/src/lib.rs");
  const main = read("src-tauri/src/main.rs");
  const cargo = read("src-tauri/Cargo.toml");

  assert.doesNotMatch(transport, /plugin-updater|download_app_update|install_app_update/);
  assert.match(transport, /invoke<UpdateInfo>\("azu_check_update"\)/);
  assert.match(transport, /invoke<void>\("azu_update_download", \{ onEvent: channel \}\)/);
  assert.match(transport, /invoke<void>\("azu_update_install"\)/);
  assert.match(settings, /if \(updateState\.kind === "available"\) return void \(updateState\.canInstall \? downloadUpdate\(\) : openRecoveryPage\(\)\);/);
  assert.match(settings, /t\(updateState\.canInstall \? "Download Update" : "Open Releases Page"\)/);
  assert.match(checker, /pub const REPOSITORY: &str = "xupejcj6046-cmd\/AzuMeowSnap";/);
  assert.match(checker, /pub const VERSION: &str = concat!\(env!\("CARGO_PKG_VERSION"\), "-azusnap\.1"\);/);
  assert.match(checker, /Config::new\("AzuMeowSnap", VERSION, REPOSITORY, Kind::Portable\)/);
  assert.match(checker, /\.https_only\(true\)/, "the announce-only checker off Windows stays https only");
  assert.match(updates, /const RELEASE_PAGE: &str = "https:\/\/github\.com\/xupejcj6046-cmd\/AzuMeowSnap\/releases\/latest";/);
  assert.doesNotMatch(updates, /yuxino|tauri_plugin_updater/i);
  assert.doesNotMatch(lib, /tauri_plugin_updater|download_app_update|install_app_update/);
  for (const command of ["azu_check_update", "azu_update_download", "azu_update_install", "azu_update_cancel", "azu_update_confirm", "azu_update_notice"]) {
    assert.match(lib, new RegExp(`azu_update_check::${command},`), command);
  }
  assert.ok(main.indexOf("azu_update::run_helper_if_asked()") >= 0 && main.indexOf("azu_update::run_helper_if_asked()") < main.indexOf("kiri_lib::run()"),
    "the update helper runs before anything else");
  assert.doesNotMatch(cargo, /tauri-plugin-updater|minisign/);
  assert.match(cargo, /azu-update = /);
});

test("no update package can be fetched or trusted through the Tauri updater", () => {
  const configText = read("src-tauri/tauri.conf.json");
  const config = JSON.parse(configText);
  const defaultCapability = JSON.parse(read("src-tauri/capabilities/default.json"));
  const capability = JSON.parse(read("src-tauri/capabilities/updater.json"));

  assert.equal(config.bundle.createUpdaterArtifacts, false);
  assert.equal(config.plugins?.updater, undefined, "no updater endpoint or public key");
  assert.doesNotMatch(configText, /pubkey|minisign|31A21C6A860C11FF/i);
  assert.deepEqual(defaultCapability.permissions.filter((permission) => /^(?:updater|process):/.test(permission)), []);
  assert.deepEqual(capability.windows, ["library"]);
  assert.deepEqual(capability.permissions.filter((permission) => permission.startsWith("updater:")), []);
});

test("CI signs updater artifacts without exposing a private key", () => {
  const build = read(".github/workflows/build.yml");
  const release = read(".github/workflows/release.yml");
  const packager = read("scripts/package-macos-release.sh");

  for (const source of [build, release]) {
    assert.match(source, /secrets\.TAURI_SIGNING_PRIVATE_KEY/);
    assert.match(source, /secrets\.TAURI_SIGNING_PRIVATE_KEY_PASSWORD/);
    assert.doesNotMatch(source, /BEGIN (?:OPENSSH |RSA )?PRIVATE KEY/);
  }
  assert.match(release, /updaterJsonPreferNsis:\s*true/);
  assert.match(release, /uploadUpdaterJson:\s*true/);
  assert.match(release, /uploadUpdaterSignatures:\s*true/);
  assert.match(packager, /security find-generic-password/);
  assert.match(packager, /kiri\.app\.tar\.gz/);
  assert.match(packager, /TAURI_SIGNING_PRIVATE_KEY_PASSWORD/);
});

// Run the actual update component's handlers with isolated IPC and hook state.
// No network, installer or user library is touched by these regressions.
const { createLibraryHarness, nodes, deferred, settleRequests } = await import('./helpers/library-render-harness.mjs');
function updaterHarness(windows = true, portable = false, linux = false, options = {}) {
  const pending = deferred();
  const installs = [];
  let checks = 0;
  let closes = 0;
  let downloads = 0;
  let releaseOpens = 0;
  let progress;
  let restarts = 0;
  let confirms = 0;
  const update = { version: '9.9.9', currentVersion: '1.5.0', body: 'Release notes',
    canInstall: options.canInstall ?? (windows && !linux),
    close: async () => { closes++; },
    download: callback => { downloads++; progress = callback; return options.download ? options.download(downloads) : pending.promise; },
    install: async options => { installs.push(options); },
  };
  const settings = read('src/settings/SettingsView.tsx');
  const source = `import React, {useState, useRef, useEffect} from 'react';
    import {api} from '../lib/ipc';
    import {KiriIcon} from '../components/KiriIcons';
    import { useAppUpdater, stateDetails } from '../settings/useAppUpdater';
    const t = value => value, fmt = (value, arg) => value.replace('%@', arg);
    const SupportLinks = 'support-links', ReleaseNotes = 'release-notes';
    ${settings.slice(settings.indexOf('function AboutSettingsSection'), settings.indexOf('function GeneralSettingsSection'))}
    export function TestAbout() { return AboutSettingsSection({ updater: useAppUpdater() }); }`;
  const harness = createLibraryHarness({ check: async () => { checks++; return options.check ? options.check(update) : update; },
    getVersion: async () => '1.5.0', isPortableBuild: async () => portable,
    platformCapabilities: options.capabilities ?? (async () => ({ manualUpdates: linux })),
    takeRolledBackNotice: options.rolledBack ?? (async () => null),
    confirmStarted: async () => { confirms++; },
    openReleasePage: async () => { releaseOpens++; },
    relaunch: async () => { restarts++; } }, source, {
      navigator: { userAgent: linux ? 'Linux' : windows ? 'Windows' : 'Macintosh' },
      isVisible: async () => options.visible ?? false,
      globals: options.globals,
    });
  const component = harness.mount('TestAbout');
  const render = () => component.render();
  const button = () => nodes(render()).find(node => node?.type === 'button' && node.props.className?.split(' ').includes('kiri-update-button'));
  return { pending, installs, render, button, progress: event => progress(event),
    restarts: () => restarts, checks: () => checks, releaseOpens: () => releaseOpens, confirms: () => confirms,
    focus: () => harness.emit("libraryFocus", { payload: true }),
    unmount: () => component.unmount(), closes: () => closes, downloads: () => downloads };
}

function statusOf(h) {
  return nodes(h.render()).filter(node => typeof node === 'string');
}

test('Windows: a found update shows its notes, downloads only on request, then installs and closes', async () => {
  for (const portable of [false, true]) {
    let downloads = 0;
    const h = updaterHarness(true, portable, false, { visible: true, download: () => { downloads++; return Promise.resolve(); } });
    h.render(); await settleRequests(); h.render(); await settleRequests();
    assert.equal(h.checks(), 1, 'portable and installed builds both check');
    assert.equal(h.confirms(), 1, 'the running version confirms that it started');
    assert.ok(statusOf(h).includes('Kiri v9.9.9 is available.'));
    assert.ok(nodes(h.render()).some(node => node?.type === 'release-notes' && node.props.notes === 'Release notes'), 'the signed notes are shown before downloading');
    assert.equal(h.downloads(), 0, 'nothing is downloaded until the user asks');
    assert.ok(nodes(h.button()).includes('Download Update'));
    h.button().props.onClick(); await settleRequests();
    assert.equal(downloads, 1);
    assert.ok(nodes(h.button()).includes('Install and Restart'));
    assert.deepEqual(h.installs, [], 'installing waits for the second press');
    h.button().props.onClick(); await settleRequests();
    assert.equal(h.installs.length, 1);
    assert.ok(statusOf(h).includes('Kiri will close briefly and reopen after the update.'));
    assert.equal(h.releaseOpens(), 0);
    h.unmount(); await settleRequests();
  }
});

test('Windows: a folder that cannot update itself says so and opens the Releases page', async () => {
  const h = updaterHarness(true, true, false, { visible: true, download: () => Promise.reject(Object.assign(new Error('manual'), { name: 'ManualUpdateError' })) });
  h.render(); await settleRequests(); h.render(); await settleRequests();
  h.button().props.onClick(); await settleRequests();
  assert.ok(statusOf(h).includes("Kiri can't update itself in this folder. Download the new version from the Releases page."));
  assert.ok(nodes(h.button()).includes('Open Releases Page'));
  h.button().props.onClick(); await settleRequests();
  assert.equal(h.releaseOpens(), 1);
  assert.deepEqual(h.installs, []);
  h.unmount(); await settleRequests();
});

test('an update that did not start and was undone is reported once', async () => {
  const h = updaterHarness(true, true, false, { rolledBack: async () => ({ version: '9.9.9', reason: 'start' }) });
  h.render(); await settleRequests(); h.render();
  assert.ok(statusOf(h).includes("The update to v9.9.9 didn't start, so the previous version was restored."));
  assert.ok(nodes(h.button()).includes('Check for Updates'));
  h.unmount(); await settleRequests();
});

// AzuMeowSnap: the library is visible right after the undone update restarts
// it, so the automatic check runs at once. It must not hide the notice or
// offer the version that just failed as a new update.
const undone = "The update to v9.9.9 didn't start, so the previous version was restored.";
const memoryStorage = (values = {}) => ({ values,
  getItem: key => (key in values ? values[key] : null), setItem: (key, value) => { values[key] = String(value); } });
const headingOf = h => nodes(h.render()).find(node => node?.type === 'h2');

test('the automatic check after an undone update keeps the notice and offers no update', async () => {
  for (const found of ['same', 'none', 'offline']) {
    const storage = memoryStorage();
    const h = updaterHarness(true, true, false, { visible: true, globals: { localStorage: storage },
      rolledBack: async () => ({ version: '9.9.9', reason: 'start' }),
      check: async update => { if (found === 'offline') throw new Error('offline'); return found === 'same' ? update : null; } });
    h.render(); await settleRequests(); h.render(); await settleRequests(); h.render(); await settleRequests();
    assert.equal(h.checks(), 1, `${found}: the automatic check did run`);
    assert.ok(statusOf(h).includes(undone), `${found}: the notice stays`);
    assert.ok(nodes(headingOf(h)).includes('About'), `${found}: no "Update available"`);
    assert.ok(nodes(h.button()).includes('Check for Updates'));
    assert.ok(h.button().props.className.includes('kiri-button--secondary'), `${found}: not shown as an update`);
    assert.equal(storage.values['azu-update-failed-version'], '9.9.9', 'the failed version is remembered');
    h.focus(); await settleRequests();
    assert.ok(statusOf(h).includes(undone), `${found}: focusing again does not hide it`);
    assert.equal(h.downloads(), 0);
    h.unmount(); await settleRequests();
  }
});

test('after a restart the failed version is still not offered automatically, but a press offers to try again', async () => {
  const storage = memoryStorage({ 'azu-update-failed-version': '9.9.9' });
  let downloads = 0;
  const h = updaterHarness(true, true, false, { visible: true, globals: { localStorage: storage },
    download: () => { downloads++; return Promise.resolve(); } });
  h.render(); await settleRequests(); h.render(); await settleRequests(); h.render();
  assert.equal(h.checks(), 1);
  assert.ok(statusOf(h).includes(undone), 'About says why no update is offered');
  assert.ok(nodes(headingOf(h)).includes('About'));
  h.button().props.onClick(); await settleRequests();
  assert.equal(h.checks(), 2, 'the press checks again');
  assert.ok(statusOf(h).includes("v%@ didn't start on this computer last time, so the previous version was restored. You can try it again.".replace('%@', '9.9.9')));
  assert.ok(nodes(h.button()).includes('Download Update'));
  assert.equal(downloads, 0, 'nothing is downloaded until the second press');
  h.button().props.onClick(); await settleRequests();
  assert.equal(downloads, 1, 'the user can choose to try that version again');
  h.unmount(); await settleRequests();
});

test('a newer version than the one that failed is offered as usual', async () => {
  const storage = memoryStorage({ 'azu-update-failed-version': '9.9.8' });
  const h = updaterHarness(true, true, false, { visible: true, globals: { localStorage: storage } });
  h.render(); await settleRequests(); h.render(); await settleRequests();
  assert.ok(statusOf(h).includes('Kiri v9.9.9 is available.'));
  assert.ok(nodes(headingOf(h)).includes('Update available'));
  h.unmount(); await settleRequests();
});

test('settings opens on About while the undone-update notice is showing', () => {
  const settings = read('src/settings/SettingsView.tsx');
  assert.match(settings, /const opensOnAbout = updater\.hasUpdate \|\| updater\.updateState\?\.kind === "rolledBack";/);
  assert.match(settings, /useState<SettingsTab>\(opensOnAbout \? "about" : "general"\)/);
  const zh = JSON.parse(read('src/i18n/zh-Hant.json'));
  assert.equal(zh["v%@ didn't start on this computer last time, so the previous version was restored. You can try it again."],
    'v%@ 上次在這台電腦沒有順利開啟，已經換回原本的版本。要的話可以再試一次。');
});

test('a full disk and a file that fails verification each say what to do', async () => {
  for (const [code, message, label, retries] of [
    ['disk', "There isn't enough free disk space for the update. Free up some space, then try again.", 'Retry', true],
    ['verify', "The downloaded update didn't pass verification. Download the new version from the Releases page instead.", 'Open Releases Page', false],
    ['network', "Couldn't download the update. Try again.", 'Retry', true],
  ]) {
    const h = updaterHarness(true, false, false, { visible: true, download: () => Promise.reject(new Error(code)) });
    h.render(); await settleRequests(); h.render(); await settleRequests();
    h.button().props.onClick(); await settleRequests();
    assert.equal(h.downloads(), 1);
    assert.ok(statusOf(h).includes(message), code);
    assert.ok(nodes(h.button()).includes(label), code);
    h.button().props.onClick(); await settleRequests();
    assert.equal(h.downloads(), retries ? 2 : 1, `${code}: retry downloads again only when it can help`);
    assert.equal(h.releaseOpens(), retries ? 0 : 1);
    assert.deepEqual(h.installs, []);
    h.unmount(); await settleRequests();
  }
});

for (const [platform, windows] of [['macOS', false]]) {
  test(`${platform}: a found update is announced and only opens the Releases page`, async () => {
    const h = updaterHarness(windows, false, false, { visible: true });
    h.render(); await settleRequests(); h.render(); await settleRequests();
    assert.equal(h.checks(), 1);
    assert.ok(statusOf(h).includes('Kiri v9.9.9 is available.'), 'the notice names the new version');
    assert.ok(statusOf(h).includes('Update available'), 'the heading says an update exists');
    assert.ok(nodes(h.button()).includes('Open Releases Page'));
    assert.equal(h.button().props.disabled, false);
    h.button().props.onClick(); await settleRequests();
    h.button().props.onClick(); await settleRequests();
    assert.equal(h.releaseOpens(), 2);
    assert.equal(h.downloads(), 0, 'nothing is downloaded in the app');
    assert.deepEqual(h.installs, [], 'nothing is installed in the app');
    assert.equal(h.restarts(), 0);
    assert.ok(statusOf(h).includes('Kiri v9.9.9 is available.'), 'the notice stays after opening the page');
    h.focus(); h.focus(); await settleRequests();
    assert.equal(h.checks(), 1, 'focus does not recheck a known update');
    h.unmount(); await settleRequests();
  });
}

test('no newer release reports the current version and offers another check', async () => {
  const h = updaterHarness(true, false, false, { visible: true, check: async () => null });
  h.render(); await settleRequests(); h.render(); await settleRequests();
  assert.equal(h.checks(), 1);
  assert.ok(statusOf(h).includes('Kiri v1.5.0 is up to date.'));
  assert.ok(statusOf(h).includes('About'));
  assert.ok(nodes(h.button()).includes('Check for Updates'));
  h.button().props.onClick(); await settleRequests();
  assert.equal(h.checks(), 2);
  assert.equal(h.releaseOpens(), 0);
  assert.equal(h.downloads(), 0);
  h.unmount();
});

test('a failed manual check says so and retries the check, not a download', async () => {
  let fail = true;
  const h = updaterHarness(true, false, false, { check: async update => { if (fail) throw new Error('offline'); return update; } });
  h.render(); await settleRequests();
  h.button().props.onClick(); await settleRequests();
  assert.ok(statusOf(h).includes("Couldn't check for updates. Try again."));
  assert.ok(nodes(h.button()).includes('Retry'));
  fail = false;
  h.button().props.onClick(); await settleRequests();
  assert.equal(h.checks(), 2);
  assert.ok(statusOf(h).includes('Kiri v9.9.9 is available.'));
  assert.equal(h.downloads(), 0);
  assert.deepEqual(h.installs, []);
  h.unmount();
});

test('the Traditional Chinese notice names AzuMeowSnap and the Releases page', () => {
  const zh = JSON.parse(read('src/i18n/zh-Hant.json'));
  const en = JSON.parse(read('src/i18n/en.json'));
  assert.equal(zh['Kiri %@ is available.'], '發現阿梓喵截 %@。');
  assert.equal(zh['Kiri %@ is up to date.'], '阿梓喵截 %@ 已是最新版本。');
  assert.equal(zh['Open Releases Page'], '打開 Releases 頁面');
  assert.equal(en['Kiri %@ is available.'], 'AzuMeowSnap %@ is available.');
});

test('closing the panel during a download releases its verified resource after completion', async () => {
  const h = updaterHarness();
  h.render(); await settleRequests();
  h.button().props.onClick(); await settleRequests(); h.button().props.onClick();
  h.unmount(); assert.equal(h.closes(), 0);
  h.pending.resolve(); await settleRequests();
  assert.equal(h.closes(), 1); assert.deepEqual(h.installs, []);
});

test('Windows portable build checks on request instead of sending the user to Releases', async () => {
  const h = updaterHarness(true, true, false, { check: async () => null });
  await settleRequests();
  assert.ok(nodes(h.render()).includes('Opening Kiri checks for updates.'));
  assert.ok(nodes(h.button()).includes('Check for Updates'));
  h.button().props.onClick();
  await settleRequests();
  assert.equal(h.checks(), 1);
  assert.equal(h.releaseOpens(), 0);
  assert.deepEqual(h.installs, []);
});


test('Linux packages use manual updates without querying an unsupported manifest target', async () => {
  const h = updaterHarness(false, false, true);
  h.button();
  await settleRequests();
  assert.ok(nodes(h.render()).includes('Linux updates are installed manually from a downloaded package.'));
  assert.ok(nodes(h.button()).includes('Open Releases Page'));
  h.button().props.onClick();
  await settleRequests();
  assert.equal(h.releaseOpens(), 1);
  assert.equal(h.checks(), 0);
  assert.deepEqual(h.installs, []);
});

test('hidden panels and unsupported packages do not check automatically', async () => {
  for (const [windows, portable, linux, visible] of [[false,false,false,false], [true,true,false,false], [false,false,true,true]]) {
    const h = updaterHarness(windows,portable,linux,{visible});
    h.render(); await settleRequests(); h.render(); await settleRequests();
    h.focus(); await settleRequests(); assert.equal(h.checks(),0);
    h.unmount();
  }
});

test('automatic checks are single flight and release native handles after late completion', async () => {
  const pending = deferred();
  const h = updaterHarness(false,false,false,{visible:true,check: update => pending.promise.then(() => update)});
  h.render(); await settleRequests(); h.render(); await settleRequests();
  h.focus(); h.focus(); await settleRequests(); assert.equal(h.checks(),1);
  h.unmount(); pending.resolve(); await settleRequests();
  assert.equal(h.closes(),1); assert.equal(h.downloads(),0);
});

test('automatic failures stay quiet and retry only on a later panel activation', async () => {
  let now = 1000;
  const h = updaterHarness(false,false,false,{visible:true,globals:{Date:{now:()=>now}},check:async()=>{throw Error('offline');}});
  h.render(); await settleRequests(); h.render(); await settleRequests();
  assert.equal(h.checks(),1);
  assert.ok(nodes(h.render()).includes('Opening Kiri checks for updates.'));
  assert.equal(nodes(h.render()).some(n=>n?.props?.role==='alert'),false);
  now += 299999; h.focus(); await settleRequests(); assert.equal(h.checks(),1);
  now += 1; h.focus(); await settleRequests(); assert.equal(h.checks(),2);
  h.unmount();
});

test('a successful no-update check is cached for six hours without a timer', async () => {
  let now = 1000;
  const h = updaterHarness(false,false,false,{visible:true,globals:{Date:{now:()=>now}},check:async()=>null});
  h.render(); await settleRequests(); h.render(); await settleRequests();
  assert.equal(h.checks(),1); assert.ok(nodes(h.render()).includes('Kiri v1.5.0 is up to date.'));
  now += 6*60*60*1000-1; h.focus(); await settleRequests(); assert.equal(h.checks(),1);
  now += 1; h.focus(); await settleRequests(); assert.equal(h.checks(),2);
  h.unmount();
});

test('the settings notification follows discovered availability across navigation', async () => {
  const update = { version:'9.9.9',currentVersion:'1.6.17',body:'notes',close:async()=>{},download:async()=>{},install:async()=>{} };
  const harness = createLibraryHarness({check:async()=>update},null,{isVisible:async()=>true});
  const main = harness.mount('LibraryWindow');
  main.render(); await settleRequests(); main.render(); await settleRequests();
  const picker = () => nodes(main.render()).find(n=>n?.type?.name==='SegmentedPicker');
  assert.equal(picker().props.options[4].notification,'Update available');
  picker().props.onChange(4); main.render();
  picker().props.onChange(1); main.render();
  assert.equal(picker().props.options[4].notification,'Update available');
  main.unmount();
});

test('missing or failed platform capabilities cannot trigger automatic network requests', async () => {
  for (const capabilities of [async()=>({}), async()=>{throw Error('unavailable');}]) {
    const h = updaterHarness(false,false,false,{visible:true,capabilities});
    h.render(); await settleRequests(); h.render(); await settleRequests();
    h.focus(); await settleRequests(); assert.equal(h.checks(),0);
    h.unmount();
  }
});

function supportInfoHarness(copySupportInfo) {
  const settings = read('src/settings/SettingsView.tsx');
  const source = `import React, {useState, useRef, useEffect} from 'react';
    import {api} from '../lib/ipc'; import {KiriIcon} from '../components/KiriIcons';
    import {stateDetails} from '../settings/useAppUpdater';
    const t=value=>value, fmt=(value,arg)=>value.replace('%@',arg);
    const SupportLinks = 'support-links', ReleaseNotes = 'release-notes';
    ${settings.slice(settings.indexOf('function AboutSettingsSection'), settings.indexOf('function GeneralSettingsSection'))}
    export function TestAbout() { return AboutSettingsSection({ updater: {
      currentVersion:'1.6.18', isWindows:true, isPortable:false, updateState:{kind:'idle'}, hasUpdate:false,
      checkForUpdates:()=>{}, downloadUpdate:()=>{}, installUpdate:()=>{}, restartUpdatedApp:()=>{}, openRecoveryPage:()=>{},
    }}); }`;
  const h=createLibraryHarness({copySupportInfo},source);
  h.window.setTimeout=()=>1; h.window.clearTimeout=()=>{};
  const component=h.mount('TestAbout');
  return {render:()=>component.render(),button:()=>nodes(component.render()).find(n=>n?.props?.['aria-label']==='Copy Info')};
}

test('copying support info is single-flight and shows success only after the clipboard write', async()=>{
  const pending=deferred(); let copies=0;
  const h=supportInfoHarness(()=>{copies++;return pending.promise;});
  h.button().props.onClick(); h.button().props.onClick();
  assert.equal(copies,1);
  assert.equal(h.button().props.disabled,true);
  assert.ok(!nodes(h.render()).includes('Copied'));
  pending.resolve();await settleRequests();
  assert.ok(nodes(h.render()).includes('Copied'));
  assert.equal(h.button().props.disabled,false);
});

test('clipboard failure keeps support copying retryable without claiming success',async()=>{
  let copies=0;
  const h=supportInfoHarness(async()=>{if(++copies===1)throw Error('Clipboard busy');});
  h.button().props.onClick();await settleRequests();
  assert.ok(nodes(h.render()).includes("Couldn't copy info. Try again."));
  assert.ok(!nodes(h.render()).includes('Copied'));
  h.button().props.onClick();await settleRequests();
  assert.equal(copies,2);
  assert.ok(nodes(h.render()).includes('Copied'));
  assert.ok(!nodes(h.render()).includes("Couldn't copy info. Try again."));
});


test('support folder menu targets fixed locations and restores focus on Escape', async () => {
  const calls = []; let focused = 0; let focusedLabel = '';
  const source = 'import React from "react";\n' + read('src/settings/SupportLinks.tsx');
  for (const isWindows of [false, true]) {
    const h = createLibraryHarness({openSupportFolder: async folder => calls.push(folder), openProjectPage: async () => calls.push('project')}, source, {
      modules: {'lucide-react': {ChevronDown:'icon'}},
      attachRef(node) {
        if (!node.props.ref) return;
        node.props.ref.current = {getBoundingClientRect:()=>({left:90,bottom:100}), focus(){ focused++; focusedLabel=nodes(node).filter(n=>typeof n==='string').join(''); }, contains:()=>false,
          querySelector:()=>({focus(){ focused++; }})};
      },
    });
    h.window.innerWidth=600; h.window.innerHeight=400;
    const c=h.mount('SupportLinks',{isWindows});
    const trigger=()=>nodes(c.render()).find(n=>n?.props?.['aria-haspopup']==='menu');
    trigger().props.onClick(); let tree=c.render();
    assert.equal(nodes(tree).filter(n=>n?.props?.role==='menuitem').length,isWindows?4:2);
    const menu=nodes(tree).find(n=>n?.props?.role==='menu');
    menu.props.onKeyDown({key:'Escape',preventDefault(){},stopPropagation(){}});
    assert.equal(trigger().props['aria-expanded'],false); assert.ok(focused>0);
    trigger().props.onClick();
    nodes(c.render()).find(n=>n?.props?.role==='menu').props.onKeyDown({key:'Tab',preventDefault(){},stopPropagation(){}});
    assert.equal(trigger().props['aria-expanded'],false); assert.equal(focusedLabel,'GitHub');
    trigger().props.onClick();tree=c.render();
    nodes(tree).find(n=>n?.props?.role==='menuitem'&&nodes(n).includes('Logs Folder')).props.onClick();
    await settleRequests(); assert.equal(calls.at(-1),'logs'); assert.equal(trigger().props['aria-expanded'],false);
    nodes(c.render()).find(n=>n?.type==='button'&&nodes(n).includes('GitHub')).props.onClick();
    await settleRequests();assert.equal(calls.at(-1),'project');c.unmount();
  }
});

test('support folder arrow keys start at the ends when focus is not on an item', () => {
  const source = 'import React from "react";\n' + read('src/settings/SupportLinks.tsx');
  let focused = '';
  const items = ['Settings Folder', 'Logs Folder', 'Error Logs Folder', 'Temporary Folder'].map((label) => ({
    label,
    focus() { focused = label; },
  }));
  const h = createLibraryHarness({}, source, { modules: { 'lucide-react': { ChevronDown: 'icon' } } });
  const c = h.mount('SupportLinks', { isWindows: true });
  nodes(c.render()).find((node) => node?.props?.['aria-haspopup'] === 'menu').props.onClick();
  const menu = nodes(c.render()).find((node) => node?.props?.role === 'menu');
  const press = (key) => menu.props.onKeyDown({
    key, preventDefault() {}, currentTarget: { querySelectorAll: () => items },
  });
  press('ArrowUp');
  assert.equal(focused, 'Temporary Folder');
  press('ArrowDown');
  assert.equal(focused, 'Settings Folder');
  press('End');
  assert.equal(focused, 'Temporary Folder');
  press('Home');
  assert.equal(focused, 'Settings Folder');
  c.unmount();
});

test('support link failures remain retryable and cannot start duplicate operations', async () => {
  const pending=deferred();let calls=0;
  const source='import React from "react";\n'+read('src/settings/SupportLinks.tsx');
  const h=createLibraryHarness({openProjectPage:()=>{calls++;return pending.promise;}},source,{modules:{'lucide-react':{ChevronDown:'icon'}}});
  const c=h.mount('SupportLinks',{isWindows:true});
  const button=()=>nodes(c.render()).find(n=>n?.type==='button'&&nodes(n).includes('GitHub'));
  button().props.onClick();button().props.onClick();assert.equal(calls,1);assert.equal(button().props.disabled,true);
  pending.reject(new Error('shell unavailable'));await settleRequests();
  assert.equal(button().props.disabled,false);assert.ok(nodes(c.render()).includes("Couldn't open the project page."));c.unmount();
});

test('support menus fit the window and flip above a bottom-edge trigger without covering it', () => {
  const source='import React from "react";\n'+read('src/settings/SupportLinks.tsx');
  for (const [width,height,left,top] of [[980,640,478,472],[720,520,610,460],[980,720,415,120]]) {
    const bottom=top+36;
    const h=createLibraryHarness({},source,{
      modules:{'lucide-react':{ChevronDown:'icon'}},
      attachRef(node) {
        if(node.props.ref) node.props.ref.current={getBoundingClientRect:()=>({left,top,bottom}),
          querySelector:()=>({focus(){}}),contains:()=>false};
      },
    });
    h.window.innerWidth=width;h.window.innerHeight=height;
    const c=h.mount('SupportLinks',{isWindows:true});
    nodes(c.render()).find(n=>n?.props?.['aria-haspopup']==='menu').props.onClick();
    const menu=nodes(c.render()).find(n=>n?.props?.role==='menu').props.style;
    assert.ok(menu.left>=8 && menu.left+menu.width<=width-8);
    assert.ok(menu.top>=8 && menu.top+menu.maxHeight<=height-8);
    assert.ok(menu.top>=bottom+6 || menu.top+menu.maxHeight<=top-6,
      'menu must leave its trigger visible when either side has room');
    c.unmount();
  }
});
