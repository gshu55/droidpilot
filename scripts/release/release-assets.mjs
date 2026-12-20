import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { readFileSync, readdirSync } from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const read = path => readFileSync(path, 'utf8');
const json = path => JSON.parse(read(path));

export function releaseInfo(tag) {
  if (!/^v\d+\.\d+\.\d+$/.test(tag)) throw new Error('Invalid stable release tag');
  const version = tag.slice(1);
  const { project, platform, channel, build } = json('updates.json');
  if (project !== 'droidpilot' || platform !== 'windows-x64' || channel !== 'stable' ||
      !Number.isInteger(build) || build < 1 || build > 65535) throw new Error('Invalid Windows update settings');
  const manifests = ['desktop/Cargo.toml', 'crates/device/Cargo.toml', 'crates/updater/Cargo.toml', 'src-tauri/Cargo.toml'];
  const versions = manifests.map(file => read(file).match(/^version = "([^"]+)"/m)?.[1]);
  versions.push(json('package.json').version, json('src-tauri/tauri.conf.json').version);
  for (const [file, app] of [['Cargo.lock', 'droidpilot-desktop'], ['src-tauri/Cargo.lock', 'droidpilot']]) {
    const lock = read(file);
    for (const name of [app, 'droidpilot-device', 'droidpilot-updater']) {
      versions.push(lock.match(new RegExp(`^name = "${name}"\\r?\\nversion = "([^"]+)"`, 'm'))?.[1]);
    }
  }
  if (versions.some(v => v !== version)) throw new Error('Version mismatch');
  const notesFile = `docs/releases/${tag}.md`;
  const notes = read(notesFile).trim();
  if (!notes || [...notes].length > 1200) throw new Error('Expected 1–1200 characters of release notes');
  return { project, platform, channel, version, build, filename: `DroidPilot_${version}_x64-setup.exe`, notesFile };
}

export function installer(info, directory) {
  const files = readdirSync(directory, { withFileTypes: true });
  const batch = files.some(entry => entry.name === 'SHA256SUMS');
  const expected = batch ? [info.filename, 'SHA256SUMS', 'build-info.txt'] : [info.filename];
  if (files.length !== expected.length || files.some(entry => !entry.isFile() || !expected.includes(entry.name))) {
    throw new Error(`Expected only ${info.filename} in the release directory`);
  }
  const file = resolve(directory, info.filename);
  const bytes = readFileSync(file);
  if (bytes.length > 512 * 1024 * 1024 || bytes.toString('ascii', 0, 2) !== 'MZ' ||
      !bytes.includes('NullsoftInst')) throw new Error('Invalid NSIS installer');
  const sha256 = createHash('sha256').update(bytes).digest('hex');
  if (batch && read(join(directory, 'SHA256SUMS')).trimEnd() !== `${sha256}  ${info.filename}`) {
    throw new Error('RustBuild SHA-256 mismatch');
  }
  return { ...info, file, size: bytes.length, sha256 };
}

function clm(args) {
  const cli = join(homedir(), '.codex', 'skills', 'clm-release', 'scripts', 'clm-release.mjs');
  return JSON.parse(execFileSync(process.execPath, [cli, ...args], {
    encoding: 'utf8', windowsHide: true, stdio: ['ignore', 'pipe', 'inherit'],
  }));
}

export function submit(asset, mode, run = clm) {
  if (!['preflight', 'upload', 'publish'].includes(mode)) throw new Error('Unknown CLM action');
  const { project, platform, channel, version, build, file, notesFile } = asset;
  const { items } = run(['list', '--project', project]);
  const existing = items.find(r => r.project === project && r.platform === platform && r.channel === channel &&
    r.version === version && r.build >= build);
  if (existing) {
    const state = existing.published_at ? 'published' : 'draft';
    throw new Error(`CLM already has ${version} #${existing.build} (${state}, SHA-256 ${existing.sha256}). Inspect the record before retrying.`);
  }
  if (mode === 'preflight') return { ...asset, uploaded: false };
  const publish = mode === 'publish';
  const args = ['upload', '--file', file, '--project', project, '--platform', platform,
    '--channel', channel, '--version', version, '--build', String(build), '--notes-file', notesFile];
  if (publish) args.push('--publish');
  const saved = run(args);
  const fields = ['project', 'platform', 'channel', 'version', 'build', 'filename', 'size', 'sha256'];
  if (saved.verified !== true || fields.some(k => saved[k] !== asset[k]) ||
      Boolean(saved.published_at) !== publish || saved.current !== publish ||
      saved.force_update !== false || saved.min_version !== null) {
    throw new Error('CLM verification failed. Inspect the record before retrying.');
  }
  return { ...asset, state: publish ? 'published' : 'draft', id: saved.id,
    ...(publish && { url: saved.url, check_url: saved.check_url }) };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [mode, tag, directory] = process.argv.slice(2);
  const info = releaseInfo(tag);
  if (mode !== 'verify') {
    const asset = installer(info, directory);
    console.log(JSON.stringify(mode === 'validate' ? asset : submit(asset, mode), null, 2));
  }
}
