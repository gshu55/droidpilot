const { test } = require('node:test');
const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const path = require('node:path');
const ts = require('typescript');
const { createPinia, setActivePinia } = require('pinia');

function load(file, mocks) {
  const { outputText } = ts.transpileModule(readFileSync(file, 'utf8'), {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  });
  const exports = {};
  const storage = new Map();
  new Function('exports', 'require', 'localStorage', outputText)(exports, name => {
    if (name in mocks) return mocks[name];
    if (name.startsWith('.')) return load(path.resolve(path.dirname(file), `${name}.ts`), mocks);
    return require(name);
  }, { getItem: key => storage.get(key), setItem: (key, value) => storage.set(key, value) });
  return exports;
}

function deferred() {
  let resolve, reject;
  const promise = new Promise((accept, fail) => { resolve = accept; reject = fail; });
  return { promise, resolve, reject };
}

function storeWith(invoke) {
  setActivePinia(createPinia());
  return load('src/stores/adb.ts', { '@tauri-apps/api/core': { invoke } }).useAdbStore();
}

test('same-model wireless devices keep distinct visible identities and safe capture names', () => {
  const { deviceName, deviceTransport, deviceCaptureName } = load('src/utils/deviceRoster.ts', {});
  const first = { serial: 'adb-one._adb-tls-connect._tcp.', model: 'Pixel' };
  const second = { serial: 'adb-two._adb-tls-connect._tcp.', model: 'Pixel' };
  assert.equal(deviceTransport(first), 'wifi');
  assert.notEqual(deviceName(first), deviceName(second));
  assert.equal(deviceName({ serial: '192.168.1.22:5555', model: 'Pixel' }), 'Pixel · 192.168.1.22:5555');
  assert.equal(deviceCaptureName('192.168.1.22:5555', 'record', 'webm'), 'droidpilot_192_168_1_22_5555_record.webm');
});

test('discovery keeps the selected device offline and ignores an older reply', async () => {
  const requests = [];
  const store = storeWith(() => { const next = deferred(); requests.push(next); return next.promise; });
  const initial = store.fetchDevices(true);
  requests[0].resolve([{ serial: 'A', status: 'device', model: 'Pixel' }, { serial: 'B', status: 'device' }]);
  await initial;
  assert.equal(store.selectedSerial, '');
  store.selectDevice('A');
  const slow = store.fetchDevices(true);
  const fast = store.fetchDevices(true);
  requests[2].resolve([{ serial: 'C', status: 'unauthorized' }, { serial: 'B', status: 'device' }]);
  await fast;
  requests[1].resolve([{ serial: 'A', status: 'device' }]);
  await slow;
  assert.equal(store.selectedSerial, 'A');
  assert.deepEqual(store.devices.map(item => [item.serial, item.status]), [['C', 'unauthorized'], ['B', 'device'], ['A', 'offline']]);
  const reconnect = store.fetchDevices(true);
  requests[3].resolve([{ serial: 'A', status: 'device' }, { serial: 'B', status: 'device' }]);
  await reconnect;
  assert.equal(store.devices.find(item => item.serial === 'A').model, 'Pixel');
  const transient = store.fetchDevices(true);
  requests[4].reject(new Error('failed to query roster'));
  await transient;
  assert.equal(store.devices.find(item => item.serial === 'A').status, 'device');
  assert.equal(store.notice, null);
});

test('first discovery only selects a single authorized device, including after an initial empty scan', async () => {
  let roster = [];
  const store = storeWith(async () => roster);
  await store.fetchDevices(true);
  roster = [{ serial: 'C', status: 'unauthorized' }, { serial: 'B', status: 'device' }];
  await store.fetchDevices(true);
  assert.equal(store.selectedSerial, 'B');
  store.selectDevice('');
  await store.fetchDevices(true);
  assert.equal(store.selectedSerial, '');
});

test('transfer and command history keep their originating serial across a focus switch, including failures', async () => {
  const calls = [];
  const store = storeWith((command, args) => { const gate = deferred(); calls.push({ command, args, gate }); return gate.promise; });
  store.devices = ['A', 'B'].map(serial => ({ serial, status: 'device' }));
  store.selectDevice('A');
  const transfer = store.runTransfer('push', 'file.txt', '/sdcard/', 'A');
  const command = store.executeCommand('shell pwd');
  store.selectDevice('B');
  assert.equal(store.transferOwner, 'A');
  assert.equal(await store.runTransfer('pull', 'local', '/sdcard/file', 'B'), false);
  assert.equal(calls.length, 2);
  assert.equal(calls[0].args.request.serial, 'A');
  assert.equal(calls[1].args.serial, 'A');
  calls[0].gate.resolve({ success: true });
  calls[1].gate.reject(new Error('offline'));
  assert.equal(await transfer, true);
  await command;
  assert.equal(store.transferRecords[0].deviceSerial, 'A');
  assert.equal(store.commandRecords[0].deviceSerial, 'A');
  assert.equal(store.commandRecords[0].status, 'failed');
  const install = store.quickInstallApk('B', 'example.apk');
  store.selectDevice('A');
  calls[2].gate.resolve({ success: true });
  await install;
  assert.equal(calls[2].args.serial, 'B');
  assert.equal(store.commandRecords[0].deviceSerial, 'B');
});

test('one native subscription routes frames, terminal output and file progress; focus gates clipboard and drops', async () => {
  const listeners = new Map();
  const register = async (name, callback) => {
    assert.equal(listeners.has(name), false);
    listeners.set(name, callback);
    return () => listeners.delete(name);
  };
  const { createWorkspaceEvents } = load('src/composables/workspaceEvents.ts', {
    '@tauri-apps/api/event': { listen: register },
    '@tauri-apps/api/webview': { getCurrentWebview: () => ({ onDragDropEvent: callback => register('drop', callback) }) },
  });
  let focus = 'A';
  const hub = createWorkspaceEvents(() => focus);
  const log = [];
  for (const [serial, id] of [['A', 10], ['B', 20]]) {
    hub.mirrors.set(id, { frame: () => log.push(`frame:${serial}`), acceptsClipboard: () => focus === serial,
      clipboard: async () => log.push(`clipboard:${serial}`) });
    hub.devices.set(serial, { progress: () => log.push(`progress:${serial}`), drop: event => log.push(`${event.type}:${serial}`) });
    hub.terminals.set(id, { output: () => log.push(`output:${serial}`) });
  }
  await Promise.all([hub.start(), hub.start()]);
  const send = (event, payload) => listeners.get(event)({ payload });
  send('scrcpy://clipboard', { sessionId: 10, text: 'old' });
  send('drop', { type: 'enter' });
  focus = 'B';
  send('drop', { type: 'drop' });
  send('scrcpy://frame', { sessionId: 10 });
  send('scrcpy://frame', { sessionId: 999 });
  send('adb://transfer-progress', { serial: 'A' });
  send('terminal-output', { sessionId: 20 });
  send('scrcpy://clipboard', { sessionId: 10, text: 'background' });
  send('scrcpy://clipboard', { sessionId: 20, text: 'current' });
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(log, ['enter:A', 'frame:A', 'progress:A', 'output:B', 'clipboard:B']);
  hub.dispose();
  assert.equal(listeners.size, 0);
});
