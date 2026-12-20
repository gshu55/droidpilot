import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { createHash } from 'node:crypto';
import { installer, releaseInfo, submit } from './release-assets.mjs';

const version = JSON.parse(readFileSync('package.json')).version;
const info = releaseInfo('v' + version);
const asset = { ...info, file: info.filename, size: 10, sha256: 'a'.repeat(64) };

test('all versions and the CLM target must match', () => {
  assert.equal(info.platform, 'windows-x64');
  assert.equal(info.channel, 'stable');
  assert.equal(info.project, 'droidpilot');
  assert.throws(() => releaseInfo('v0.0.0'), /Version mismatch/);
  assert.throws(() => releaseInfo('v1.0.0-rc.1'), /Invalid stable/);
});

test('only one NSIS installer may be staged and its SHA-256 is computed over the file', t => {
  const dir = mkdtempSync(join(tmpdir(), 'droidpilot-assets-'));
  t.after(() => rmSync(dir, { recursive: true }));
  assert.throws(() => installer(info, dir), /Expected only/);
  const file = join(dir, info.filename);
  writeFileSync(file, 'MZ');
  assert.throws(() => installer(info, dir), /Invalid NSIS/);
  const bytes = Buffer.from('MZ...NullsoftInst...');
  writeFileSync(file, bytes);
  const result = installer(info, dir);
  assert.equal(result.size, bytes.length);
  assert.equal(result.sha256, createHash('sha256').update(bytes).digest('hex'));
  writeFileSync(join(dir, 'build-info.txt'), 'rustc');
  writeFileSync(join(dir, 'SHA256SUMS'), `${result.sha256}  ${info.filename}\r\n`);
  assert.deepEqual(installer(info, dir), result);
  writeFileSync(file, Buffer.concat([bytes, Buffer.from('modified')]));
  assert.throws(() => installer(info, dir), /RustBuild SHA-256 mismatch/);
  writeFileSync(join(dir, 'another-file'), 'extra');
  assert.throws(() => installer(info, dir), /Expected only/);
});

test('preflight only lists releases, rejects duplicates and lower rebuilds', () => {
  const list = items => args => {
    assert.deepEqual(args, ['list', '--project', 'droidpilot']);
    return { items };
  };
  assert.equal(submit(asset, 'preflight', list([{ ...asset, platform: 'other' }])).uploaded, false);
  for (const mode of ['preflight', 'upload', 'publish']) {
    for (const build of [asset.build, asset.build + 1]) {
      assert.throws(() => submit(asset, mode, list([{ ...asset, build }])), /already has/);
    }
  }
});

for (const mode of ['upload', 'publish']) {
  test(mode + ' sends the correct arguments and verifies the saved record', () => {
    const publish = mode === 'publish';
    const record = { ...asset, verified: true, current: publish, force_update: false,
      min_version: null, published_at: publish ? 'published' : null };
    const mock = saved => args => {
      if (args[0] === 'list') return { items: [] };
      assert.deepEqual(args, ['upload', '--file', asset.file, '--project', 'droidpilot', '--platform', 'windows-x64',
        '--channel', 'stable', '--version', version, '--build', String(info.build),
        '--notes-file', info.notesFile, ...(publish ? ['--publish'] : [])]);
      return saved;
    };
    const saved = submit(asset, mode, mock(record));
    assert.equal(saved.state, publish ? 'published' : 'draft');
    assert.equal('url' in saved, publish);
    for (const bad of [{ verified: false }, { sha256: 'b'.repeat(64) }, { size: 2 }, { build: 0 },
      { project: 'other' }, { current: !publish }, { force_update: true }]) {
      assert.throws(() => submit(asset, mode, mock({ ...record, ...bad })), /verification failed/);
    }
  });
}

test('a failed upload is never automatically retried', () => {
  const calls = [];
  assert.throws(() => submit(asset, 'upload', ([action]) => {
    calls.push(action);
    if (action === 'list') return { items: [] };
    throw new Error('network timeout');
  }), /network timeout/);
  assert.deepEqual(calls, ['list', 'upload']);
});
