import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { createReadStream, existsSync } from 'node:fs';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { test } from 'node:test';

async function exercise(entry, host) {
  const { mockIPC, mockWindows, mockConvertFileSrc } = await import('/test-mocks.js');
  const windows = host === 'windows';
  const platform = { windows: 'Win32', linux: 'Linux x86_64', macos: 'MacIntel' }[host];
  Object.defineProperty(navigator, 'platform', { value: platform });
  Object.defineProperty(navigator, 'userAgent', { value: `Mozilla/5.0 (${platform})` });
  const volumes = '__DROIDPILOT_VOLUMES__';
  const root = windows ? 'C:\\' : '/';
  const parents = windows ? [root, 'C:\\Downloads'] : [root, host === 'macos' ? '/Users' : '/home'];
  if (!windows) parents.push(`${parents[1]}/tester`, `${parents[1]}/tester/Downloads`);
  const downloads = parents.at(-1);
  const external = { windows: 'D:\\', linux: '/media/tester/外置 盘', macos: '/Volumes/外置 盘' }[host];
  const fileName = windows ? 'notes.txt' : '资料\\样例.txt ';
  const localFile = downloads + (windows ? '\\' : '/') + fileName;
  const rowAt = path => `[data-entry-path="${CSS.escape(path)}"]`;
  const folder = path => ({ path, name: path, isDir: true });
  const calls = [];
  const starts = [];
  let roster = ['A', 'B'].map(serial => ({ serial, status: 'device', model: `Phone ${serial}` }));
  let resolveListing, delayListing = false;
  const sessions = new Map();
  const watchdogs = new Map();
  const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
  const realTimer = window.setTimeout.bind(window);
  window.setTimeout = (callback, delay, ...args) => {
    if (delay === 5000) {
      const timer = realTimer(() => {}, 60000);
      watchdogs.set(starts.at(-1), callback);
      return timer;
    }
    return realTimer(callback, delay, ...args);
  };
  const check = (condition, message) => { if (!condition) throw new Error(message); };
  const wait = async (condition, message) => {
    for (let attempt = 0; attempt < 160; attempt++) { if (condition()) return; await sleep(25); }
    throw new Error(message);
  };
  const visible = node => node && node.getClientRects().length > 0;
  const element = (selector, root = document) => [...root.querySelectorAll(selector)].find(visible);
  const click = async (selector, root = document) => {
    await wait(() => element(selector, root) && !element(selector, root).disabled, `Cannot click ${selector}`);
    element(selector, root).click(); await sleep(0);
  };
  const choose = async serial => {
    await click('.device-select-btn');
    await click(`.device-option-main:has([title="${serial}"])`);
  };
  const active = () => document.querySelector('.workspace-chip.current .chip-name')?.textContent;
  const last = command => calls.filter(call => call.command === command).at(-1)?.args;
  const emit = (event, payload) => window.__TAURI_INTERNALS__.invoke('plugin:event|emit', { event, payload });
  const remotePath = serial => `/storage/emulated/0/${serial}.txt`;
  const sample = document.createElement('canvas');
  sample.width = sample.height = 8;
  const png = sample.toDataURL().split(',')[1];
  window.VideoDecoder = class {
    constructor({ output }) { this.output = output; }
    configure() {}
    close() {}
    decode(chunk) {
      const canvas = new OffscreenCanvas(8, 8);
      const context = canvas.getContext('2d');
      context.fillStyle = ({ 1: 'red', 2: 'blue', 3: 'lime' })[chunk.timestamp];
      context.fillRect(0, 0, 8, 8);
      this.output(new VideoFrame(canvas, { timestamp: chunk.timestamp }));
    }
  };
  const picture = async (sessionId, color) => {
    await emit('scrcpy://frame', { sessionId, config: true, data: 'AAAAAWdCAAH/', pts: 0 });
    await emit('scrcpy://frame', { sessionId, keyFrame: true, data: 'AAAAAWUB', pts: color });
  };
  const colorOf = serial => Array.from(document.querySelector(`.workspace-pane[aria-label="Phone ${serial} · ${serial}"] canvas.device-canvas`).getContext('2d').getImageData(0, 0, 1, 1).data).slice(0, 3).join();
  mockWindows('main'); mockConvertFileSrc(host);
  window.isTauri = true;
  mockIPC((command, args) => {
    calls.push({ command, args });
    switch (command) {
      case 'check_adb_availability': return { available: true };
      case 'get_cargo_package_version': return '1.1.4';
      case 'plugin:app|tauri_version': return '2.0.0';
      case 'app_update_check': return {
        status: 'available', version: '3.0.0', build: 2, notes: '<b>更新说明</b>',
        required: calls.filter(c => c.command === 'app_update_check').length > 1,
      };
      case 'list_adb_devices': return roster;
      case 'plugin:path|resolve_directory': return downloads;
      case 'start_scrcpy_mirror': {
        const serial = args.request.serial;
        starts.push(serial); const sessionId = starts.length; sessions.set(serial, sessionId);
        return { serial, sessionId, deviceName: `Phone ${serial}`, width: 64, height: 64, codec: 'h264' };
      }
      case 'capture_device_screenshot': return { dataBase64: png };
      case 'list_local_entries': {
        const path = args.path || downloads;
        if (path === volumes) return { path, parentPath: null, entries: [root, external].map(folder) };
        if (path === external) return { path, parentPath: windows ? volumes : external.slice(0, external.lastIndexOf('/')), entries: [] };
        const i = parents.indexOf(path);
        check(i >= 0, `Unexpected local path: ${path}`);
        const entries = path === downloads ? [{ name: fileName, path: localFile, isDir: false }] : [folder(parents[i + 1])];
        return { path, parentPath: i === 0 ? volumes : parents[i - 1], entries };
      }
      case 'transfer_file': return { success: true, statusCode: 0, stdout: '', stderr: '', fullCommand: 'transfer' };
      case 'get_remote_text_preview_meta': return { name: `${args.serial}.txt`, path: args.path, sizeBytes: 201 * 1024 * 1024 };
      case 'list_sdcard_entries':
        if (delayListing && args.serial === 'A') { delayListing = false; return new Promise(resolve => { resolveListing = resolve; }); }
        return [{ path: remotePath(args.serial), name: `${args.serial}.txt`, isDir: false }];
      case 'delete_sdcard_entry': return { success: true, message: 'ok' };
      case 'terminal_spawn': return { sessionId: 91, shell: 'test shell' };
      case 'save_local_recording': return { success: true, stdout: 'saved' };
      default: return null;
    }
  }, { shouldMockEvents: true });
  await import(entry);
  await wait(() => calls.some(call => call.command === 'list_adb_devices'), 'Discovery did not run');
  check(starts.length === 0 && !active(), 'Discovery started or selected a device automatically');
  await choose('A'); await click('.root-mirror-actions button');
  await wait(() => watchdogs.has('A'), 'A did not attach');
  await choose('B'); await click('.root-mirror-actions button');
  await wait(() => watchdogs.has('B'), 'B did not attach');
  await click('[aria-label="Home"]');
  check(last('scrcpy_keyevent').sessionId === sessions.get('B'), 'Home reached the wrong device');
  watchdogs.get('A')();
  await wait(() => starts.length === 3 && last('attach_scrcpy_mirror').sessionId === sessions.get('A'), 'A did not retry');
  check(starts.join() === 'A,B,A', 'Background recovery followed focus');
  await picture(sessions.get('A'), 1); await picture(sessions.get('B'), 2);
  await picture(1, 2);
  check(colorOf('A') === '255,0,0' && colorOf('B') === '0,0,255', 'Frames crossed between devices or stale sessions');
  await picture(sessions.get('A'), 3);
  check(colorOf('A') === '255,0,0', 'A hidden screen should not repaint');
  await click('.compare-btn');
  check([...document.querySelectorAll('canvas.device-canvas')].filter(visible).length === 2, 'Split view must display two canvases');
  check(colorOf('A') === '0,255,0' && colorOf('B') === '0,0,255', 'Split view must restore the latest frame, even on an idle screen');
  const keyCount = calls.filter(call => call.command === 'scrcpy_keyevent').length;
  await click('.take-control');
  check(active().endsWith('A') && calls.filter(call => call.command === 'scrcpy_keyevent').length === keyCount && !last('scrcpy_touch'), 'First click must only take control');
  await click('[aria-label="Home"]');
  check(last('scrcpy_keyevent').sessionId === sessions.get('A'), 'Split view did not move control');
  document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'z', bubbles: true, cancelable: true }));
  check(last('scrcpy_text')?.sessionId === sessions.get('A') && calls.filter(call => call.command === 'scrcpy_text').length === 1, 'Typing must reach exactly one device');
  await emit('scrcpy://clipboard', { sessionId: sessions.get('B'), text: 'hidden' });
  await emit('scrcpy://clipboard', { sessionId: sessions.get('A'), text: 'focused' });
  await wait(() => last('write_text_clipboard')?.text === 'focused', 'Focused clipboard not received');
  check(!calls.some(call => call.command === 'write_text_clipboard' && call.args.text === 'hidden'), 'Background device changed clipboard');
  await click('.exit-compare');
  await click('[aria-label="录屏"]');
  await wait(() => element('.recording-float'), 'A recording did not start');
  await choose('B'); await picture(sessions.get('A'), 1);
  check(colorOf('A') === '255,0,0', 'A background recording needs live frames');
  await choose('A'); await click('[aria-label="停止录屏"]');
  await wait(() => last('save_local_recording')?.fileName.includes('_A_record.'), 'Recording did not save with its device name');
  await click('[aria-label="设备截图"]');
  check(last('capture_device_screenshot').serial === 'A', 'Native screenshot did not follow the active screen');
  await wait(() => element('.image-editor-canvas') || document.querySelector('[data-tab-key^="image-editor:"], [data-tab-key^="screenshot:"]'), 'Screenshot editor did not open');
  document.body.dispatchEvent(new KeyboardEvent('keydown', {
    key: 'f', altKey: true, ctrlKey: host !== 'macos', metaKey: host === 'macos', bubbles: true, cancelable: true,
  }));
  await wait(() => element('.system-pane .file-path-bar')?.textContent === downloads, 'Host shortcut did not open file transfer');
  const localTools = () => element('.system-pane .file-pane-actions');
  const remoteTools = () => element('.device-pane .file-pane-actions');
  const transfer = '[aria-label="传输"]';
  const dialog = () => element('dialog[open][role="alertdialog"]');
  const localRow = rowAt(localFile);
  const remoteRow = `[data-entry-path="${remotePath('A')}"]`;
  const pathLabel = () => element('.system-pane .file-path-bar')?.textContent;
  const goUp = async expected => {
    element('.system-pane .file-parent-row').dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    await wait(() => pathLabel() === expected, `Parent should be ${expected}`);
  };
  for (const parent of parents.slice(0, -1).reverse()) await goUp(parent);
  await goUp('此电脑');
  check(element('.system-pane .file-parent-row').disabled, 'Volume list has no parent');
  await click(remoteRow);
  check(element(transfer, remoteTools()).disabled, 'A volume list is not a download destination');
  await click(remoteRow);
  await click(rowAt(external));
  await wait(() => pathLabel() === external, 'Volume row did not open');
  await goUp('此电脑');
  await click(rowAt(root));
  for (const child of parents.slice(1)) {
    await wait(() => element(rowAt(child)), 'Directory missing');
    element(rowAt(child)).dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
  }
  await wait(() => pathLabel() === downloads, 'Unable to return to downloads');
  for (const [row, tools] of [[localRow, localTools], [remoteRow, remoteTools]]) {
    await click(row);
    check(element(row).getAttribute('aria-pressed') === 'true' && !element(transfer, tools()).disabled, 'Selection did not enable transfer');
    await click(row);
    check(element(row).getAttribute('aria-pressed') === 'false' && element(transfer, tools()).disabled, 'Second click did not clear the selection');
  }
  await click(localRow); await click(transfer, localTools());
  check(last('transfer_file').request.direction === 'push' && last('transfer_file').request.serial === 'A'
    && last('transfer_file').request.localPath === localFile, 'Computer toolbar must upload the selected local path to A');
  await click(remoteRow); await click(transfer, remoteTools());
  check(last('transfer_file').request.direction === 'pull' && last('transfer_file').request.remotePath === remotePath('A')
    && last('transfer_file').request.localPath === downloads, 'Device toolbar must download to the open local directory');
  await click('[aria-label="预览"]', remoteTools());
  check(dialog()?.textContent.includes('A.txt') && dialog().contains(document.activeElement), 'Large preview did not open the shared dialog');
  await click('.btn-ghost', dialog());
  check(!last('prepare_remote_preview_file'), 'Cancelled preview downloaded the file');
  await click('[aria-label="删除"]', remoteTools());
  check(dialog()?.textContent.includes(remotePath('A')) && document.activeElement.matches('.btn-ghost'), 'A delete prompt missing target path or cancel focus');
  await click('.btn-ghost', dialog());
  check(!dialog() && !last('delete_sdcard_entry'), 'Cancel deleted a file');
  await click('[aria-label="删除"]', remoteTools());
  await choose('B'); await click('[aria-label="文件传输"]');
  await wait(() => element(`[data-entry-path="${remotePath('B')}"]`), 'B listing missing');
  check(!dialog() && !element(`[data-entry-path="${remotePath('A')}"]`), 'File state leaked from A');
  await choose('A');
  check(!dialog(), 'Old delete confirmation survived a focus switch');
  delayListing = true;
  await click('[aria-label="刷新"]', remoteTools());
  await wait(() => resolveListing, 'A directory request not pending');
  await choose('B'); resolveListing([{ name: 'late-A', path: remotePath('A'), isDir: false }]); await sleep(10);
  check(element(`[data-entry-path="${remotePath('B')}"]`) && !element(`[data-entry-path="${remotePath('A')}"]`), 'Late A listing replaced B');
  await click(`[data-entry-path="${remotePath('B')}"]`); await click('[aria-label="删除"]', remoteTools());
  await click('.btn-danger', dialog());
  check(last('delete_sdcard_entry').serial === 'B' && last('delete_sdcard_entry').path === remotePath('B'), 'Delete must bind path and device');
  const toast = element('.toast[role="status"]');
  check(toast?.textContent.includes('ok') && getComputedStyle(toast).bottom !== 'auto' && getComputedStyle(toast).right !== 'auto', 'File feedback was not in the shared bottom-right toast');
  await click('[aria-label="快捷终端"]');
  await wait(() => last('terminal_spawn')?.serial === 'B', 'Terminal was not bound to B');
  roster = [{ serial: 'C', status: 'unauthorized' }, { serial: 'A', status: 'device', model: 'Phone A' }];
  await wait(() => document.querySelector('.device-select-btn').textContent.includes('离线'), 'Unplug was not detected');
  check(active().endsWith('B') && document.querySelector('[aria-label="Home"]').disabled, 'Losing B transferred control');
  check(last('stop_scrcpy_mirror').sessionId === sessions.get('B'), 'Unplug stopped another stream');
  await choose('A'); await click('.root-mirror-actions button');
  await click('[aria-label="Home"]');
  check(last('scrcpy_keyevent').sessionId === sessions.get('A') && starts.length === 3, 'A did not survive B disconnect');
  await click('.workspace-chip:has([title="B"]) .close-btn');
  check(dialog()?.textContent.includes('Phone B'), 'Close workspace did not identify B');
  await click('.btn-ghost', dialog());
  check(document.querySelector('.workspace-chip [title="B"]'), 'Cancel closed the workspace');
  await click('.workspace-chip:has([title="B"]) .close-btn');
  await click('.btn-primary', dialog());
  check(!document.querySelector('.workspace-chip [title="B"]') && active().endsWith('A') && !last('execute_adb_command'), 'Closing a workspace must not disconnect or switch devices');
  await sleep(4300);
  check(!element('.toast'), 'Toast did not dismiss automatically');
  await click('.root-settings-action-btn'); await click('.settings-tab:last-child');
  check(document.querySelectorAll('.update-panel button').length === 1, 'Expected exactly one update button');
  await click('.update-panel button');
  const update = () => element('dialog.update-dialog[open]');
  await wait(update, 'Missing update confirmation');
  check(!last('app_update_install') && update().textContent.includes('3.0.0') &&
    update().textContent.includes('构建 2') && update().textContent.includes('<b>更新说明</b>') &&
    !update().querySelector('b'), 'The offer must show the build and plain text notes before installing');
  await click('.btn-ghost', update());
  check(!last('app_update_install') && !update(), 'Later must cancel the optional update');
  await click('.update-panel button');
  await wait(update, 'Missing required update');
  update().dispatchEvent(new Event('cancel', { cancelable: true }));
  await sleep(0);
  check(update()?.textContent.includes('退出应用') && !last('app_update_install'), 'Required update was skipped');
  await click('.btn-primary', update());
  await wait(() => last('app_update_install'), 'Confirmation did not start the installer');
  check(calls.filter(c => c.command === 'app_update_install').length === 1, 'Update flow repeated the installation');
}

const candidates = [process.env.CHROME_BIN, 'C:/Program Files/Google/Chrome/Application/chrome.exe', 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe', '/usr/bin/chromium', '/usr/bin/google-chrome', '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome'];
const browser = candidates.find(candidate => candidate && existsSync(candidate));
for (const host of ['windows', 'linux', 'macos']) {
  test(`two devices in the built desktop UI with ${host} paths and shortcuts`, { skip: !browser && 'Set CHROME_BIN to run this test', timeout: 60000 }, () => runBrowser(host));
}

async function runBrowser(host) {
  const root = path.resolve('dist');
  const index = await readFile(path.join(root, 'index.html'), 'utf8');
  const entry = index.match(/<script type="module"[^>]*src="([^"]+)"[^>]*><\/script>/);
  assert.ok(entry, 'Build the frontend before running the browser test');
  const script = `(${exercise.toString()})(${JSON.stringify(entry[1])}, ${JSON.stringify(host)}).then(() => report('ok'), err => report(err.stack || String(err))); function report(result) { return fetch('/result', {method:'POST', body: result}); }`;
  const html = index.replace(entry[0], '<script type="module" src="/exercise.js"></script>');
  let finish;
  const result = new Promise(resolve => { finish = resolve; });
  const server = createServer(async (request, response) => {
    const pathname = new URL(request.url, 'http://localhost').pathname;
    if (pathname === '/result' && request.method === 'POST') {
      let body = ''; for await (const part of request) body += part;
      response.end(); finish(body); return;
    }
    if (pathname === '/') { response.setHeader('Content-Type', 'text/html; charset=utf-8'); response.end(html); return; }
    if (pathname === '/exercise.js') { response.setHeader('Content-Type', 'application/javascript'); response.end(script); return; }
    const file = pathname === '/test-mocks.js' ? path.resolve('node_modules/@tauri-apps/api/mocks.js') : path.resolve(root, `.${pathname}`);
    if (pathname !== '/test-mocks.js' && !file.startsWith(root + path.sep)) { response.writeHead(404).end(); return; }
    response.setHeader('Content-Type', ({ '.js': 'application/javascript', '.css': 'text/css', '.wasm': 'application/wasm' })[path.extname(file)] || 'application/octet-stream');
    createReadStream(file).on('error', () => response.writeHead(404).end()).pipe(response);
  });
  const profile = await mkdtemp(path.join(tmpdir(), 'droidpilot-ui-'));
  let chrome, timer;
  try {
    server.listen(0, '127.0.0.1'); await once(server, 'listening');
    chrome = spawn(browser, ['--headless=new', '--no-first-run', '--disable-extensions', '--disable-sync', '--disable-background-networking', `--user-data-dir=${profile}`, '--window-size=1350,900', `http://127.0.0.1:${server.address().port}`], { windowsHide: true, stdio: 'ignore' });
    chrome.once('error', error => finish(error.message));
    chrome.once('exit', code => finish(`Browser exited: ${code}`));
    timer = setTimeout(() => finish('Browser timed out before reporting its results'), 45000);
    assert.equal(await result, 'ok');
  } finally {
    clearTimeout(timer);
    if (chrome?.pid && chrome.exitCode === null && chrome.signalCode === null) { const closed = once(chrome, 'exit'); chrome.kill(); await closed; }
    server.closeAllConnections(); server.close();
    if (path.dirname(profile) === tmpdir() && path.basename(profile).startsWith('droidpilot-ui-')) await rm(profile, { recursive: true, force: true, maxRetries: 8, retryDelay: 150 });
  }
}
