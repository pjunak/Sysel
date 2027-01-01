# Security

Sysel handles copies of everything that matters to its user. This page says what
it is meant to protect against, how, and where that ends.

## What it protects against

| Threat | Protection |
|---|---|
| Someone gets the backup disk or a cloud copy | Archives are encrypted. The key next to them opens only with the password. Names, sizes, times and file counts are visible, but no contents or file names. |
| Someone gets this computer | The password is not on it, so existing encrypted backups stay closed. |
| Someone pretends to be the server | `ssh` accepts only a server whose identity the user has confirmed. Sysel never does this for the user. |
| The transfer breaks, the disk fails | Every archive is checked for completeness and read back before it counts. |
| A harmful archive or server | Restoring writes only inside a new folder, never replaces a file, never writes through a link, and refuses paths that lead elsewhere. |
| A false update | Installed only when the user clicks, and only if it is signed with the owner's key, for exactly the version that was announced. A changed file is refused, and so is an old version passed off as new. |
| Google, or someone who gets into the Google account | Only encrypted backups go to Google Drive. They see what the finder of a backup disk sees. |
| Other users of the server | They cannot see what is backed up. Temporary snapshots are in a folder that only the owner can open. |

## What it does not protect against

- **Losing the password.** There is no way back in, except with the recovery key
  itself, if you wrote it down. Keep a copy of one of them on paper.
- **A password that can be guessed.** Whoever has the backup disk can try
  passwords without limit. Each try costs about a second and 256 MB of memory,
  which makes a long password safe but does not save a common one.
- **Malware on this computer.** It can delete backups on any disk it can reach,
  and read files that are not encrypted. Keep one copy that is usually
  disconnected, or in a service that keeps deleted files for a while.
- **Forged backups.** Anyone with the public key, which is in the settings, can
  make an archive that opens with the recovery key. Encryption hides contents, it
  does not prove who wrote them. The checksum finds damage, not deliberate change.
- **A server that has been taken over.** It can send false data. Older backups
  are the remedy.
- **A GitHub account that has been taken over.** The release workflow signs with a
  key that GitHub stores as a secret, see [RELEASING.md](RELEASING.md). So whoever
  controls the account can offer any program as an update. It reaches a computer
  only when its user clicks Update now, but nothing in the app gives it away.
- **The first download.** The installer has no certificate from Microsoft's list, so
  Windows warns about an unknown publisher. Download it only from the releases of
  this repository.
- **Names in the history.** `history.jsonl`, next to the settings, names files that
  could not be read. It stays on this computer.
- **Reading back from memory.** The check after writing may be served from the
  system's cache and not from the disk itself. Checking a backup again later, in the
  history or with `sysel verify`, is the stronger test.

## Keys

Sysel creates an [age](https://age-encryption.org) key pair of the hybrid
post-quantum type. The settings contain the public half, which can only encrypt.
So a backup needs no password, and Sysel never stores one.

The private half is the recovery key. It is random and never stored as it is.
Sysel locks it with the user's password, in age's own format (scrypt, work factor
18), and keeps the locked key in the settings and next to the backups. That way a
backup disk and the password are enough on any computer.

- Passwords have at least 15 characters. There are no rules about special
  characters: length is what helps.
- A new password locks the same key again, so old backups need no change. A copy
  of the locked key that someone made earlier still opens with the old password.
- `sysel key show` shows the recovery key itself, to keep on paper. It opens the
  backups without the password.
- Without `locked_key` in the settings, only the recovery key opens the backups.
  Nothing on the backup disk can then be attacked by guessing.

Passwords and keys are typed without being shown, unless the user asks for it in the
app, or read from a file. They cannot be given on the command line, which other
programs can read and shells remember.

Encryption comes from the `age` crate, which its authors still call beta. The
format itself is stable, and archives also open with the original `age` program.

## The settings password

This one is optional and has nothing to do with the backups. Once it is set, the
window and the tray ask for it before they change anything: backups, servers,
settings, pausing, skipping, or whether a copy is kept for good. Looking at the
overview and the history, starting or stopping a backup and getting files back need
no settings password. It is asked for again once the window has been closed.

It keeps other people at the same computer from changing things by hand. **It does
not stop someone who can edit the files of the Windows account**, use the command
line or end the program.

It has at least 8 characters. The settings hold no password but `settings_lock`: a
key that opens nothing, locked with the password like the recovery key. If it is
forgotten, delete `settings_lock` from the settings file.

## SSH

Sysel never asks for an SSH password. It runs `ssh` with password prompts,
forwarding and trust on first use turned off.

- **A new server.** The app shows its fingerprint and how to look up the real one.
  To get it, `ssh` connects without signing in, so the server learns nothing, not
  even which keys the user has. Only when the user confirms it is that identity
  added to `~/.ssh/known_hosts`.
- **A server whose identity has changed.** The app warns and offers no way to
  accept it. Remove the old line from `known_hosts` yourself if the change is real.
- **The key to sign in.** Either one that Sysel makes for itself, which the app
  recommends, or one that the user already has. Sysel's own is `ssh_key` next to the
  settings. It has no password, since nobody is there to type it at night. Whoever
  can read the file can sign in, so its line for the server starts with `restrict`,
  which turns off terminals and forwarding. It does not limit which commands can run.

The account it uses can do on the server whatever that account is allowed to do.
A separate account that can only read the folder is better than an administrator.

A job's `before` command is run by the server's shell exactly as written. Whoever
can change the settings file can run commands on the server. The command is stored
as plain text, so it must not contain a password.

## Google Drive

Nothing goes there unless the user chooses it for a backup and signs in. Only
encrypted backups can, with their manifests and the locked key.

- **Signing in** happens in the user's browser, so Sysel never sees the Google
  password. The browser brings the answer back to an address on this computer. Sysel
  accepts only the answer to its own question, and a code that another program steals
  on the way is worthless (PKCE).
- **The permission** covers only files that Sysel has made itself (`drive.file`). It
  cannot read, change or even list anything else on the Drive.
- **Where it is kept:** in the Credential Manager of Windows, encrypted for the
  Windows account, never in the settings. Programs that run in the same account can
  read it there. They could then delete the backups on the Drive, but not open them.
- **Signing out** deletes it here and takes it back at Google. The user can also take
  it back in the settings of the Google account.
- **Old copies are deleted for good**, not moved to the trash, where they would still
  take up space.
- The client id and "client secret" in the program identify Sysel to Google. Anyone
  can read them in any copy. They open nothing by themselves.

## Updates

Once a day, an installed copy asks GitHub for the newest version. GitHub sees the
internet address of the computer, as with any website. Nothing else is sent, and it
can be turned off in the settings. A backup itself never contacts anyone but the
user's own server and, if the user has chosen that, Google Drive.

## In the code

- `unsafe` is forbidden in this repository, with one exception: asking Windows
  whether a full-screen program is running. The libraries for compression,
  cryptography and the window do use it.
- Data from outside is not trusted: tar entries, the report, manifests and
  messages from the server are checked or cleaned before use.
- The window can only use what is in the program, never anything from the network,
  and only the commands in `commands.rs`. Updates are fetched by the app, not by it. A password typed there is passed on once
  and not kept, but the browser component may leave traces in memory.
- Errors, `Debug` output and logs never contain the recovery key or the password.
- CI checks all dependencies for known vulnerabilities and the repository for secrets.

## Reporting a problem

Please use "Report a vulnerability" on the repository's Security page, not a
public issue. This is one person's spare-time project, so please allow some time
for an answer.
