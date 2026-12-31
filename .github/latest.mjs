// Prints latest.json, which tells installed copies of Sysel about a new version.
//
//   node .github/latest.mjs INSTALLER VERSION > latest.json
//
// The signature must be next to the installer.

import { readFileSync } from 'node:fs';
import { basename } from 'node:path';

const [installer, version] = process.argv.slice(2);
const signature = readFileSync(`${installer}.sig`, 'utf8').trim();

// Every installed copy would refuse an update that was signed with another key.
const settings = new URL('../crates/sysel-app/tauri.conf.json', import.meta.url);
const { pubkey } = JSON.parse(readFileSync(settings, 'utf8')).plugins.updater;
if (keyId(pubkey) !== keyId(signature)) {
  throw new Error('The signing key does not belong to pubkey in tauri.conf.json.');
}

const release = `https://github.com/pjunak/sysel/releases/download/v${version}`;
const platform = { signature, url: `${release}/${basename(installer)}` };
console.log(
  JSON.stringify(
    { version, pub_date: new Date().toISOString(), platforms: { 'windows-x86_64': platform } },
    null,
    2,
  ),
);

/** Minisign puts the same eight bytes into a key and into its signatures. */
function keyId(text) {
  const data = Buffer.from(text, 'base64').toString().split('\n')[1] ?? '';
  const id = Buffer.from(data, 'base64').subarray(2, 10).toString('hex');
  if (id.length !== 16) throw new Error('There is no key, or it is damaged. See docs/RELEASING.md.');
  return id;
}
