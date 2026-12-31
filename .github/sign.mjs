// Signs a drafted release on the computer of its owner, see docs/RELEASING.md.
//
//   node .github/sign.mjs v0.2.0 C:\path\to\sysel.key
//
// It fetches the installer from the draft, asks for the password of the key, and
// adds latest.json, which tells installed copies of Sysel about the new version.

import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const REPOSITORY = 'pjunak/sysel';
const APP = fileURLToPath(new URL('../crates/sysel-app/', import.meta.url));

// The message is enough. Where in this file it happened helps nobody.
process.on('uncaughtException', (error) => {
  console.error(error.message);
  process.exitCode = 1;
});

const [tag, key] = process.argv.slice(2);
if (!/^v\d/.test(tag ?? '') || !key) {
  stop('Usage: node .github/sign.mjs v0.2.0 PATH_OF_THE_KEY');
}
const version = tag.slice(1);

const { isDraft } = JSON.parse(gh('view', tag, '--json', 'isDraft'));
if (!isDraft) stop(`${tag} is published already. Change nothing that others may have.`);

const folder = mkdtempSync(join(tmpdir(), 'sysel-release-'));
try {
  gh('download', tag, '--pattern', '*-setup.exe', '--dir', folder);
  const [name, ...others] = readdirSync(folder);
  if (!name || others.length > 0) stop('The draft must have exactly one installer.');
  const installer = join(folder, name);

  const tauri = join(APP, 'ui/node_modules/@tauri-apps/cli/tauri.js');
  const sign = ['signer', 'sign', '-f', key, '--app-version', version, installer];
  // The password goes straight to the signing tool.
  execFileSync(process.execPath, [tauri, ...sign], { stdio: 'inherit' });
  const signature = readFileSync(`${installer}.sig`, 'utf8').trim();

  // Every installed copy would refuse an update that was signed with another key.
  const settings = JSON.parse(readFileSync(join(APP, 'tauri.conf.json'), 'utf8'));
  if (keyId(settings.plugins.updater.pubkey) !== keyId(signature)) {
    stop('This key does not belong to pubkey in tauri.conf.json.');
  }

  const url = `https://github.com/${REPOSITORY}/releases/download/${tag}/${name}`;
  const latest = {
    version,
    pub_date: new Date().toISOString(),
    platforms: { 'windows-x86_64': { signature, url } },
  };
  const file = join(folder, 'latest.json');
  writeFileSync(file, JSON.stringify(latest, null, 2));
  gh('upload', tag, file, '--clobber');
  console.log(`\n${tag} is signed. Installed copies find it once you publish the draft.`);
} finally {
  rmSync(folder, { recursive: true, force: true });
}

function gh(command, ...args) {
  return execFileSync('gh', ['release', command, ...args, '--repo', REPOSITORY], {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'inherit'],
  });
}

/** Minisign puts the same eight bytes into a key and into its signatures. */
function keyId(text) {
  const data = Buffer.from(text, 'base64').toString().split('\n')[1] ?? '';
  const id = Buffer.from(data, 'base64').subarray(2, 10).toString('hex');
  if (id.length !== 16) stop('pubkey in tauri.conf.json is missing or damaged.');
  return id;
}

function stop(message) {
  throw new Error(message);
}
