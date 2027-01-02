# Architecture

```text
crates/sysel-core/   the engine: a library without any interface
crates/sysel-cli/    `sysel`, a thin command line around it
crates/sysel-app/    the Windows tray app
```

Anything that both programs need belongs in `sysel-core`.

## One backup, step by step

```text
source ──tar──▶ check ──▶ zstd ──▶ age ──▶ SHA-256 ──▶ NAME.partial
                                                            │
                 delete old backups ◀── rename ◀── read back and compare
```

1. `job.rs` picks the source, destination and key, and puts the locked recovery
   key next to the backups.
2. `archive/write.rs` locks the destination, deletes leftovers of a crash and
   opens `NAME.partial`.
3. `source/` writes a tar stream into it. All data passes through in small
   blocks, so memory use does not depend on the size of the backup.
4. The file is read back and its checksum compared.
5. The manifest is written and the file gets its final name.
6. `archive::prune` deletes the backups that `retention.rs` does not keep.

If any of the first five steps fails, the partial file is deleted and step 6 does
not happen.

## Modules of `sysel-core`

| Module | Responsibility |
|---|---|
| `config` | Settings file: reading, checking, saving |
| `schedule` | When the next run is due. Pure calculation |
| `retention` | Which backups to keep. Pure calculation |
| `job` | One run from start to finish |
| `source` | Turns a folder into a tar stream, or adds up its sizes: `local`, or `server` with `agent.py`. `connect` gets to know a new server |
| `inspect` | Checks a tar stream while copying it |
| `archive` | Archive files: names, manifests, locked keys, pinning, writing, checking, restoring |
| `crypto` | Keys, the password and encryption |
| `disk` | Free space |
| `history` | Log of past runs |
| `report` | What the source says about its files |

## The tray app

| Module of `sysel-app` | Responsibility |
|---|---|
| `worker` | The one thread that waits, runs backups and uploads them, one at a time |
| `plan` | Which backup is due: set times, retries, skipped days. Pure calculation |
| `google` | Google Drive: signing in (`account`), single files (`drive`), and what to send, delete and fetch (`copies`) |
| `status` | The state in words, for the tray and the window |
| `tray` | Icon and menu |
| `window` | Opens the window. It is gone, with all its memory, once closed |
| `commands` | What the window can ask for |
| `lock` | The optional password that protects the settings |
| `updates` | Looks for new versions and installs them |
| `system` | What only Windows can do: full-screen check, registry, notifications |

The worker looks at the clock, the settings and the history every 30 seconds. It
does not sleep until the exact time, because the computer may sleep too, and its
clock or the settings may change. The files are read again only if they changed, so
the command line and a text editor can be used at the same time.

`state.json`, next to the settings, holds what the history cannot say: when a
backup was added, what was skipped, which failed run will be repeated, and whether
the newest backup has reached Google Drive. Without it, the app still works.

A failure that may go away by itself is tried again after 5 and after 30 minutes.
Only then is the user told. Everything else is reported at once, since repeating a
refused sign-in could get the computer blocked. A backup that was cut short because
the app or Windows closed is due again at the next start.

The window is a small React app in `ui/`, shown by the WebView2 of Windows. It has
no logic of its own: it asks for data, shows it and sends requests. `api.ts` lists
all of them and must match `commands.rs`. The app checks everything that arrives,
as it does with a settings file that was edited by hand.

Pages that show something (`Overview`, `Restore`, `History`) are kept apart from
those that change something. If there is a settings password, the window hides the
latter, but what counts is `commands.rs`: `Backend::edit` and `check_lock` refuse
every change until the password has been entered.

The picture at the top of the overview (`Scene`) shows the state of the app: the
sysel sleeps, carries, waits or is alarmed. One grain in its burrow stands for one
copy, and so it does next to each backup.

## Google Drive

The engine knows nothing about it but the setting `google_drive`. A backup is made in
a folder first, as always. If it is to be only on Google Drive, that folder is
`waiting` in the app's local data.

Uploading is a separate step of the worker, with its own retries, so that a broken
connection never makes Sysel read the files again. `plan` compares the newest backup
in the history with what `state.json` says about uploads. Then `copies` does this:

1. Put the folder `Sysel`, the locked key and the manifest on the Drive.
2. Upload the archive in parts. `upload.json` remembers where, so that it goes on
   after a broken connection or a restart.
3. Compare Google's SHA-256 with the one in the manifest. A file that differs is
   deleted again, and the upload counts as failed.
4. Delete the local copy, if the backup is to be only on Google Drive.
5. Delete the older copies on the Drive that `retention.rs` does not keep.

Files on the Drive carry notes that only Sysel sees: what they are, the id of their
key, and whether to keep them for good. Two computers with different keys therefore
never delete each other's backups.

The tests in `google/fake.rs` run against a made-up Google. To try the whole app with
it, start `cargo test -p sysel-app serve -- --ignored`, and a debug build with
`SYSEL_MADE_UP_GOOGLE` set to the address that it prints. `SYSEL_GOOGLE_CLIENT_ID` and
`SYSEL_GOOGLE_CLIENT_SECRET` must be `sysel` and `not secret` while building. Such a
copy opens no browser, so open the address from the window yourself.

## Updates

Once a day, `updates` reads `latest.json` from the newest release on GitHub. That
only announces a version. Nothing is installed until the user clicks Update now.
Then the installer is downloaded, its signature is checked, `Worker::hold` keeps
backups from starting, and the app ends. The installer replaces the program and
starts it again. Settings, history and backups are not in its folder. Unless the
user says otherwise, the message about a new version waits while a full-screen
program is running.

Only a copy from the installer does this, and only if `pubkey` in
`tauri.conf.json` is set. A copy built by hand never asks GitHub for anything.

## Decisions

**The system's `ssh`, not an SSH library.** It is maintained by others, already
knows the user's keys and hosts, and keeps private keys out of Sysel. It is part
of Windows 10 and later.

**A Python script on the server.** Reading live SQLite databases safely needs a
program next to them. Python is on almost every server and its standard library
has all that is needed. `agent.py` is sent through standard input for each run,
so there is nothing to install, update or clean up. The settings travel inside
it, not on the command line, where other users of the server could read them.

**Google's interface, not its synced folder.** A synced folder cannot tell whether a
file has arrived, and it keeps every backup on this computer as well. Saving into one
still works, since it is just a folder.

**Full copies, not increments.** Each backup is one file that depends on no
other. The price is disk space.

**A report as the last entry.** The end of a `tar` stream does not prove that it
is complete. A connection can break between two files. The report can only be
written by a source that reached the end, and its file count must match what
arrived.

**Files that cannot be read do not stop a backup.** One locked file should not
cost all the others. They are counted and named, and the interface must show
them. If the disk fails in the middle of a file, zeros take the place of the rest,
and the file is reported too. A folder without a single readable file is an error,
since it usually means that a drive is missing.

**Retention counts backups, not age.** If backups fail for two months, the last
good ones are still there.

**A password that locks a key, not a password as the key.** Encrypting with the
password directly would mean storing it for the nightly run. With a key pair, the
run needs only the public half, and the password can change without touching old
backups. See [SECURITY.md](SECURITY.md).

## Adding things

- **A new kind of source** is a variant of `config::Source` and a module in
  `source/`. It must end its stream with a `Report` and turn all its failures
  into errors.
- **A change to the report, the manifest or the settings** that older versions
  would misread needs a new version number, and code that still reads the old one.
  People must be able to open their old backups.
