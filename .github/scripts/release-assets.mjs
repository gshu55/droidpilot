import { readFileSync, writeFileSync, readdirSync, mkdirSync, copyFileSync, unlinkSync } from 'node:fs';
import { join, basename, resolve } from 'node:path';
import { createHash, createPublicKey, verify } from 'node:crypto';

const args = process.argv.slice(2);
const outputIndex = args.indexOf('--output');
const output = outputIndex < 0 ? 'release-assets' : args.splice(outputIndex, 2)[1];
const [mode, tag, platform, root] = args;
if (!/^v\d+\.\d+\.\d+$/.test(tag)) throw new Error('Invalid stable release tag');
const version = tag.slice(1);
const readJson = path => JSON.parse(readFileSync(path, 'utf8'));
const installer = `DroidPilot_${version}_x64-setup.exe`;
const portable = `DroidPilot_${tag}_windows_x64_portable.exe`;
const downloads = { 'windows-x86_64': installer, 'windows-x86_64-portable': portable };
const expected = [installer, `${installer}.sig`, portable, 'latest.json', 'latest.json.sig'].sort();
const publicKey = () => readJson('src-tauri/tauri.conf.json').plugins.updater.pubkey;
const packet = value => Buffer.from(Buffer.from(value, 'base64').toString('utf8').split(/\r?\n/)[1], 'base64');
const digest = data => createHash('sha256').update(data).digest('hex');
const releaseUrl = file => `https://github.com/gshu55/droidpilot/releases/download/${tag}/${encodeURIComponent(file)}`;
const sameKeys = (value, keys) => JSON.stringify(Object.keys(value).sort()) === JSON.stringify([...keys].sort());
function verifySignature(data, signature) {
  const keyPacket = packet(publicKey());
  const sig = packet(signature);
  const [, , comment, whole] = Buffer.from(signature, 'base64').toString('utf8').trimEnd().split(/\r?\n/);
  const key = createPublicKey({ key: Buffer.concat([Buffer.from('302a300506032b6570032100', 'hex'), keyPacket.subarray(10)]), format: 'der', type: 'spki' });
  if (sig.subarray(0, 2).toString() !== 'ED' || !sig.subarray(2, 10).equals(keyPacket.subarray(2, 10)) ||
      !verify(null, createHash('blake2b512').update(data).digest(), key, sig.subarray(10)) ||
      !comment?.startsWith('trusted comment: ') || !verify(null, Buffer.concat([sig.subarray(10), Buffer.from(comment.slice('trusted comment: '.length))]), key, Buffer.from(whole, 'base64'))) {
    throw new Error('Invalid updater signature');
  }
}
function checksums() {
  const names = readdirSync(output).filter(name => name !== 'SHA256SUMS.txt').sort();
  if (JSON.stringify(names) !== JSON.stringify(expected)) throw new Error('Unexpected Windows release assets');
  const manifestData = readFileSync(join(output, 'latest.json'));
  verifySignature(manifestData, readFileSync(join(output, 'latest.json.sig'), 'utf8').trim());
  const manifest = JSON.parse(manifestData);
  if (manifest.version !== version || !sameKeys(manifest.native, Object.keys(downloads)) ||
      !sameKeys(manifest.platforms, ['windows-x86_64'])) throw new Error('Invalid Windows update manifest');
  for (const [target, file] of Object.entries(downloads)) {
    const data = readFileSync(join(output, file));
    const item = manifest.native[target];
    if (!data.length || item.file !== file || item.size !== data.length || item.sha256 !== digest(data)) throw new Error(`Package mismatch: ${file}`);
  }
  const signature = readFileSync(join(output, `${installer}.sig`), 'utf8').trim();
  verifySignature(readFileSync(join(output, installer)), signature);
  if (manifest.platforms['windows-x86_64'].signature !== signature || manifest.platforms['windows-x86_64'].url !== releaseUrl(installer)) throw new Error('Classic updater package mismatch');
  return names.map(name => `${digest(readFileSync(join(output, name)))}  ${name}`).join('\n') + '\n';
}
const copy = (path, name = basename(path)) => {
  const destination = join(output, name);
  if (resolve(path) !== resolve(destination)) copyFileSync(path, destination);
};
if (mode === 'verify') {
  const manifests = ['desktop/Cargo.toml', 'crates/device/Cargo.toml', 'src-tauri/Cargo.toml'];
  const versions = manifests.map(file => readFileSync(file, 'utf8').match(/^version = "([^"]+)"/m)?.[1]);
  versions.push(readJson('package.json').version, readJson('src-tauri/tauri.conf.json').version);
  for (const [file, names] of [['Cargo.lock', ['droidpilot-desktop', 'droidpilot-device']], ['src-tauri/Cargo.lock', ['droidpilot', 'droidpilot-device']]]) {
    const lock = readFileSync(file, 'utf8');
    for (const name of names) versions.push(lock.match(new RegExp(`^name = "${name}"\\r?\\nversion = "([^"]+)"`, 'm'))?.[1]);
  }
  if (versions.some(v => v !== version)) throw new Error('Version mismatch');
  if (!readFileSync(`docs/releases/${tag}.md`, 'utf8').trim()) throw new Error('Missing release notes');
} else if (mode === 'stage') {
  if (platform !== 'windows-x86_64') throw new Error('Only Windows releases are supported');
  mkdirSync(output, { recursive: true });
  const updater = join(root, 'bundle/nsis', installer);
  const signature = readFileSync(`${updater}.sig`, 'utf8').trim();
  verifySignature(readFileSync(updater), signature);
  copy(join(root, 'droidpilot.exe'), portable);
  copy(updater);
  copy(`${updater}.sig`);
  writeFileSync(join(output, `${platform}.json`), JSON.stringify({ version, signature, url: releaseUrl(installer) }));
} else if (mode === 'merge') {
  const native = {};
  for (const [platform, file] of Object.entries(downloads)) {
    const data = readFileSync(join(output, file));
    if (!data.length) throw new Error(`Empty package: ${file}`);
    native[platform] = { file, size: data.length, sha256: digest(data) };
  }
  const platforms = {};
  for (const target of ['windows-x86_64']) {
    const fragment = readJson(join(output, `${target}.json`));
    if (fragment.version !== version) throw new Error('Artifact version mismatch');
    const { signature, url } = fragment;
    const file = decodeURIComponent(new URL(url).pathname.split('/').pop());
    if (!readdirSync(output).includes(file)) throw new Error('Missing update package');
    platforms[target] = { signature, url };
  }
  unlinkSync(join(output, 'windows-x86_64.json'));
  writeFileSync(join(output, 'latest.json'), JSON.stringify({ version, notes: readFileSync(`docs/releases/${tag}.md`, 'utf8'), pub_date: new Date().toISOString(), platforms, native }, null, 2));
} else if (mode === 'checksums' || mode === 'validate') {
  const sums = checksums();
  if (mode === 'checksums') writeFileSync(join(output, 'SHA256SUMS.txt'), sums);
  else if (readFileSync(join(output, 'SHA256SUMS.txt'), 'utf8') !== sums) throw new Error('Release checksums mismatch');
} else throw new Error('Unknown release operation');
