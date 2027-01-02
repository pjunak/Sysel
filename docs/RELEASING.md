# Releasing

A release is a Windows installer that is signed, so that installed copies can
update themselves safely. Only the owner of the repository makes one.

GitHub builds and signs the installer. Installed copies only announce a new version,
and their users decide when to install it.

## Once: the signing key

Whoever has this key can sign a program that installed copies accept. Create it
yourself, and give it to nobody but GitHub, which stores it as a secret.

1. In `crates/sysel-app/ui`, after `npm ci`, create it outside of the repository.
   It asks for a password. Choose a long one.

   ```sh
   npm run tauri -- signer generate --write-keys C:\path\of\your\choice\sysel.key
   ```

2. Keep `sysel.key` and its password in a password manager and in one more place.
   **If you lose either, installed copies cannot be updated any more.** Everyone
   then has to install the next version by hand.
3. Put the content of `sysel.key.pub` into `pubkey` in
   `crates/sysel-app/tauri.conf.json` and commit that. It is not a secret.
4. On GitHub, under Settings, Environments, create `release` and limit it to tags
   that match `v*`. Then nothing but a release can read its secrets.
5. Give it the key and the password. The second command asks for the password:

   ```powershell
   Get-Content -Raw C:\path\of\your\choice\sysel.key | gh secret set TAURI_SIGNING_PRIVATE_KEY --env release
   gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD --env release
   ```

Without `pubkey`, the app still builds and installs, but never looks for updates,
and the workflow refuses to draft a release.

## Once: Google Drive

Google lets only registered programs in. Without this, everything else works, and the
window does not mention Google Drive.

1. In the [Google Cloud console](https://console.cloud.google.com), create a project
   and enable the Google Drive API in it.
2. Under Google Auth Platform, choose Get started. Fill in the name `Sysel` and your
   address, and choose External as the audience. Add no logo: it needs a review.
3. Under Data Access, add only the scope `.../auth/drive.file`, and save. It is not a
   sensitive one, so Google does not have to review the program.
4. Under Branding, add `junak.eu` as an authorized domain, then the
   [home page](https://petr.junak.eu/sysel/) and the
   [privacy policy](https://petr.junak.eu/sysel/privacy/), and save. Google publishes
   nothing without them, and they must be on a domain of your own. Both are in
   [petr.junak.eu](https://github.com/pjunak/petr.junak.eu). Under Audience, choose
   Publish app. While it is in testing, every sign-in ends after seven days.
5. Under Clients, create one of the type Desktop app.
6. Give its id and secret to GitHub. Both commands ask for the value:

   ```powershell
   gh variable set SYSEL_GOOGLE_CLIENT_ID
   gh secret set SYSEL_GOOGLE_CLIENT_SECRET
   ```

The next release contains them. Google calls the second one a secret, but it is part
of every copy of the program. For a build of your own, set both as environment
variables. Keep the registration: without it, nobody can sign in any more, and a new
one cannot see the files of the old one.

Until Google has verified the branding, its sign-in page shows the domain instead of
the name. That does not limit anything. If Sysel starts to handle data differently,
change the privacy policy before the release.

## Every time

1. Change `version` in `Cargo.toml`, run the [checks](../AGENTS.md#checks), which
   also update `Cargo.lock`, and commit both.
2. Push the commit, then a tag for it: `git tag v0.2.0` and
   `git push origin v0.2.0`.
3. [The workflow](../.github/workflows/release.yml) checks everything again, builds
   the installer, signs it and makes a draft that nobody else sees.
4. Install it from the draft and make a backup with it.
5. Edit the notes and publish the draft. **Installed copies find it from that
   moment on.**

To withdraw a version, publish a newer one. Installed copies never go back to an
older one. Deleting the release stops only those that have not updated yet.

## Trying an installer

Start the workflow by hand on GitHub, or build one here, in `crates/sysel-app/ui`:

```sh
npm run tauri -- build --ci -- --locked
```

It ends up in `target/release/bundle/nsis`. It is not signed, which matters only for
updates.
