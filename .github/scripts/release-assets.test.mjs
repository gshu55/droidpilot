import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, mkdirSync, readFileSync, writeFileSync, rmSync, readdirSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { generateKeyPairSync, randomBytes, sign, createHash } from 'node:crypto';
import { spawnSync } from 'node:child_process';

const script = resolve('.github/scripts/release-assets.mjs');
const tag = 'v9.9.9';
const installer = 'DroidPilot_9.9.9_x64-setup.exe';
const portable = `DroidPilot_${tag}_windows_x64_portable.exe`;
function fixture(t) {
  const cwd = mkdtempSync(join(tmpdir(), 'droidpilot-release-'));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  const { publicKey, privateKey } = generateKeyPairSync('ed25519');
  const id = randomBytes(8);
  const packet = Buffer.concat([Buffer.from('Ed'), id, publicKey.export({ format: 'der', type: 'spki' }).subarray(-32)]);
  const pubkey = Buffer.from(`untrusted comment: test key\n${packet.toString('base64')}\n`).toString('base64');
  mkdirSync(join(cwd, 'src-tauri'), { recursive: true });
  writeFileSync(join(cwd, 'src-tauri/tauri.conf.json'), JSON.stringify({ version: '9.9.9', plugins: { updater: { pubkey } } }));
  mkdirSync(join(cwd, 'build/bundle/nsis'), { recursive: true });
  writeFileSync(join(cwd, 'build/bundle/nsis', installer), 'installer bytes');
  writeFileSync(join(cwd, 'build/droidpilot.exe'), 'portable bytes');
  mkdirSync(join(cwd, 'docs/releases'), { recursive: true });
  writeFileSync(join(cwd, `docs/releases/${tag}.md`), '中文 Windows 更新说明');
  const signature = data => {
    const sig = sign(null, createHash('blake2b512').update(data).digest(), privateKey);
    const packet = Buffer.concat([Buffer.from('ED'), id, sig]);
    const comment = 'test release';
    const whole = sign(null, Buffer.concat([sig, Buffer.from(comment)]), privateKey);
    return Buffer.from(`untrusted comment: test signature\n${packet.toString('base64')}\ntrusted comment: ${comment}\n${whole.toString('base64')}\n`).toString('base64');
  };
  writeFileSync(join(cwd, 'build/bundle/nsis', `${installer}.sig`), signature(Buffer.from('installer bytes')));
  const run = (...args) => spawnSync(process.execPath, [script, ...args], { cwd, encoding: 'utf8' });
  const ok = (...args) => {
    const result = run(...args);
    assert.equal(result.status, 0, result.stderr);
  };
  const prepare = () => {
    ok('stage', tag, 'windows-x86_64', 'build');
    ok('merge', tag);
    writeFileSync(join(cwd, 'release-assets/latest.json.sig'), signature(readFileSync(join(cwd, 'release-assets/latest.json'))));
    ok('checksums', tag);
  };
  return { cwd, run, ok, prepare, asset: name => join(cwd, 'release-assets', name) };
}

test('Windows releases retain signed installed and portable updater packages', t => {
  const f = fixture(t);
  f.prepare();
  f.ok('validate', tag);
  const manifest = JSON.parse(readFileSync(f.asset('latest.json'), 'utf8'));
  assert.deepEqual(Object.keys(manifest.platforms), ['windows-x86_64']);
  assert.deepEqual(Object.keys(manifest.native), ['windows-x86_64', 'windows-x86_64-portable']);
  assert.equal(manifest.notes, '中文 Windows 更新说明');
  assert.equal(manifest.platforms['windows-x86_64'].url, `https://github.com/gshu55/droidpilot/releases/download/${tag}/${installer}`);
  assert.deepEqual(readdirSync(join(f.cwd, 'release-assets')).sort(), [installer, `${installer}.sig`, portable, 'latest.json', 'latest.json.sig', 'SHA256SUMS.txt'].sort());
  assert.equal(readFileSync(f.asset('SHA256SUMS.txt'), 'utf8').trim().split('\n').length, 5);
});

test('other platforms and incorrectly signed installers are rejected', t => {
  const f = fixture(t);
  assert.notEqual(f.run('stage', tag, 'darwin-aarch64', 'build').status, 0);
  writeFileSync(join(f.cwd, 'build/bundle/nsis', installer), 'corrupted installer');
  const result = f.run('stage', tag, 'windows-x86_64', 'build');
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /Invalid updater signature/);
});

test('signed manifest rejects changed package bytes', t => {
  const f = fixture(t);
  f.prepare();
  writeFileSync(f.asset(portable), 'changed portable');
  const result = f.run('validate', tag);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /Package mismatch/);
});

test('changed manifest, checksum list and unexpected platform files are rejected', t => {
  const f = fixture(t);
  f.prepare();
  const sums = readFileSync(f.asset('SHA256SUMS.txt'));
  writeFileSync(f.asset('SHA256SUMS.txt'), 'invalid checksums');
  assert.match(f.run('validate', tag).stderr, /Release checksums mismatch/);
  writeFileSync(f.asset('SHA256SUMS.txt'), sums);
  writeFileSync(f.asset('linux.deb'), 'old platform');
  assert.match(f.run('validate', tag).stderr, /Unexpected Windows release assets/);
  rmSync(f.asset('linux.deb'));
  writeFileSync(f.asset('latest.json'), '{}');
  assert.match(f.run('validate', tag).stderr, /Invalid updater signature/);
});

test('application versions include both Cargo lockfiles', t => {
  const f = fixture(t);
  for (const path of ['desktop/Cargo.toml', 'crates/device/Cargo.toml', 'src-tauri/Cargo.toml']) {
    mkdirSync(resolve(f.cwd, path, '..'), { recursive: true });
    writeFileSync(join(f.cwd, path), 'version = "9.9.9"\n');
  }
  writeFileSync(join(f.cwd, 'package.json'), '{"version":"9.9.9"}');
  writeFileSync(join(f.cwd, 'Cargo.lock'), 'name = "droidpilot-desktop"\nversion = "9.9.9"\nname = "droidpilot-device"\nversion = "9.9.9"\n');
  writeFileSync(join(f.cwd, 'src-tauri/Cargo.lock'), 'name = "droidpilot"\nversion = "9.9.9"\nname = "droidpilot-device"\nversion = "9.9.9"\n');
  f.ok('verify', tag);
  writeFileSync(join(f.cwd, 'Cargo.lock'), 'name = "droidpilot-desktop"\nversion = "9.9.8"\n');
  assert.match(f.run('verify', tag).stderr, /Version mismatch/);
});
