const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const ts = require('typescript');

// Exercise the real composable with IPC mocked; no WebView or installer is launched.
function controller(invoke) {
  const source = fs.readFileSync('src/composables/useAppUpdate.ts', 'utf8');
  const { outputText } = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2020 } });
  const exports = {};
  vm.runInNewContext(outputText, { exports, Date, console, require: (name) => {
    if (name === '@tauri-apps/api/core') return { invoke, Channel: class {} };
    return require(name);
  } });
  return exports.useAppUpdate;
}

const offer = { status: 'available', version: '3.0.0', build: 2, notes: '中文更新', required: false };

test('one check survives a tab switch and waits for explicit confirmation', async () => {
  let complete;
  const calls = [];
  const useUpdate = controller(command => { calls.push(command); return new Promise(resolve => { complete = resolve; }); });
  const update = useUpdate();
  const pending = update.check();
  await update.check();
  assert.equal(useUpdate().state.phase, 'checking');
  complete(offer);
  await pending;
  assert.equal(useUpdate().state.update.build, 2);
  assert.equal(update.state.phase, 'available');
  update.dismiss();
  await update.install();
  assert.equal(update.state.update, null);
  assert.deepEqual(calls, ['app_update_check']);
});

test('download failure preserves the offer and retry restarts at zero', async () => {
  let channel;
  let rejectInstall;
  let installs = 0;
  const update = controller((command, args) => {
    if (command === 'app_update_check') return Promise.resolve(offer);
    installs++;
    return new Promise((_, reject) => { channel = args.progress; rejectInstall = reject; });
  })();
  await update.check();
  for (const attempt of [1, 2]) {
    const pending = update.install();
    await update.install();
    assert.equal(installs, attempt);
    assert.equal(update.state.percent, 0);
    channel.onmessage({ phase: 'downloading', percent: 50 });
    assert.equal(update.state.percent, 50);
    update.dismiss();
    rejectInstall({ code: 'download', detail: 'SHA-256 mismatch' });
    await pending;
    assert.equal(update.state.phase, 'error');
    assert.equal(update.state.errorCode, 'download');
    assert.equal(update.busy.value, false);
    assert.equal(update.state.update.version, offer.version);
    channel.onmessage({ phase: 'installing', percent: 100 });
    assert.equal(update.state.phase, 'error', 'late progress must not overwrite a terminal error');
  }
});

test('a required update cannot be dismissed or cleared by rechecking', async () => {
  const commands = [];
  const update = controller(async command => {
    commands.push(command);
    return { ...offer, required: true };
  })();
  await update.check();
  update.dismiss();
  await update.check();
  assert.equal(update.state.update.required, true);
  await update.install();
  assert.deepEqual(commands, ['app_update_check', 'app_update_install']);
});

test('failed recheck clears optional install metadata', async () => {
  let calls = 0;
  const update = controller(() => ++calls === 1 ? Promise.resolve(offer) : Promise.reject({ code: 'check' }))();
  await update.check();
  await update.check();
  assert.equal(update.state.update, null);
  await update.install();
  assert.equal(calls, 2);
  assert.equal(update.state.errorCode, 'check');
});

for (const status of ['no_release', 'current']) {
  test(status + ' does not start the installer', async () => {
    let calls = 0;
    const update = controller(() => { calls++; return Promise.resolve({ status }); })();
    await update.check();
    await update.install();
    assert.equal(update.state.phase, status);
    assert.equal(calls, 1);
  });
}
