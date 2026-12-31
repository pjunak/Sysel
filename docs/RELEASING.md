# Releasing

A release is a Windows installer that is signed, so that installed copies can
update themselves safely. Only the owner of the repository makes one.

## Once: the signing key

Whoever has this key can send a program to every computer that runs Sysel. Create
it yourself, on your own computer, and give it to nobody.

1. In `crates/sysel-app/ui`, after `npm ci`, create it outside of the repository
   and choose a long password:

   ```sh
   npm run tauri -- signer generate --write-keys C:\path\of\your\choice\sysel.key
   ```

2. Keep `sysel.key` and its password in a password manager and in one more place.
   **If you lose either, installed copies cannot be updated any more.** Everyone
   then has to install the next version by hand.
3. Put the content of `sysel.key.pub` into `pubkey` in
   `crates/sysel-app/tauri.conf.json` and commit that. It is not a secret.
4. On GitHub, under Settings, Environments, create `release`. Limit it to tags
   that match `v*`, add yourself as a required reviewer, and add two secrets:
   `TAURI_SIGNING_PRIVATE_KEY` with the content of `sysel.key`, and
   `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`.

Without `pubkey`, the app still builds and installs, but never looks for updates.

## Every time

1. Change `version` in `Cargo.toml`, run the [checks](../AGENTS.md#checks), which
   also update `Cargo.lock`, and commit both.
2. Push the commit, then a tag for it: `git tag v0.2.0` and
   `git push origin v0.2.0`.
3. [The workflow](../.github/workflows/release.yml) checks everything again, builds
   the installer, and asks for your approval before it signs. The result is a
   draft that nobody else sees.
4. Install it from the draft and make a backup with it. Then edit the notes and
   publish it. **Installed copies find it from that moment on.**

To withdraw a version, publish a newer one. Installed copies never go back to an
older one. Deleting the release stops only those that have not updated yet.

## Trying an installer

Start the workflow by hand on GitHub, or build one here:

```sh
npm run tauri -- build --ci -- --locked
```

It ends up in `target/release/bundle/nsis`. It is not signed, which matters only for
updates.
