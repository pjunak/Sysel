# Sysel

Sysel (Czech for ground squirrel, an animal that lives on what it stored) is a
small backup tool for one person with a computer and a server. Once a day it
fetches a folder from the server over SSH, or packs a local one. It encrypts the
result, checks it, and keeps a sensible number of old copies.

It is made for its author's own setup, but nothing about that setup is built in.
If yours is similar, you are welcome to it.

> **Status: early.** The engine, its command line and the Windows app work, but few
> people have used them. Try restoring before you rely on it.

## What it does

- **Nothing to install on the server.** It needs SSH and Python 3.7 or later.
- **Databases are safe to copy while in use.** Every SQLite database is saved as
  a consistent snapshot and checked. Others can be dumped by a command that you
  set to run first.
- **Encrypted before it reaches the disk**, separately for each backup if you
  like. Only your password opens the backups, and it is never stored.
- **Complete or not there.** An archive gets its final name only after it has
  been read back and compared. Old copies are deleted only after that.
- **Google Drive, if you like.** The Windows app can put encrypted backups there, in
  addition to a folder or instead of one. It sees no other files on your Drive.
- **Says what is missing.** Files that could not be read are listed, not hidden.
- **No lock-in.** Archives are ordinary `tar`, `zstd` and `age` files.
  [Opening them without Sysel](docs/FORMAT.md) takes one command.

Every backup is a full copy. That is simple and robust, but it suits gigabytes,
not terabytes. For more than that, use [restic](https://restic.net) or
[Borg](https://www.borgbackup.org).

## On Windows, with the app

Download the installer from the newest
[release](https://github.com/pjunak/sysel/releases/latest) and start it. Windows
warns about an unknown publisher, because the installer has no paid certificate:
choose More info, then Run anyway. Sysel tells you when there is a new version, and
installs it when you click.

It leads you to the first backup: what to save, how to reach your server, where to
put the backups, and the password that opens them. Save that password in a password
manager and on paper. **Without it, nobody can open the encrypted backups.** After
that, Sysel lives in the tray.

In the window, Overview and History show how the backups are doing. Get files back
lists every copy that there is, in folders and on Google Drive. Backups, Servers and
Settings are for changing things, and can have a password of their own, set under
Settings, Passwords.

For Google Drive, choose it as the destination of a backup and sign in in your
browser. Each backup is uploaded right after it is finished. Old copies there are
deleted by the same rules as in a folder, but only after the new one has arrived
undamaged.

If that computer is gone, install Sysel on another one, choose Get files back, open
the backup file or look on Google Drive, and enter the password. A backup in a folder
needs the `sysel-key-….age` file next to it, so always copy the whole folder.

To build the app yourself, you need [Rust](https://rustup.rs), whose right version
installs itself, and [Node.js](https://nodejs.org). Such a copy does not look for
updates, and it offers Google Drive only with a
[registration of your own](docs/RELEASING.md#once-google-drive).

```sh
cd crates/sysel-app/ui
npm ci
npm run build
cd ../../..
cargo build --release
target/release/sysel-app
```

## On the command line

This also works on Linux. You need [Rust](https://rustup.rs).

```sh
cargo build --release --package sysel-cli
target/release/sysel key new
```

It asks for a password. Then write a settings file, by default
`%APPDATA%\Sysel\config.toml` on Windows and `~/.config/sysel/config.toml`
elsewhere:

```toml
version = 1
public_key = "age1pq1..."          # both from `sysel key new`
locked_key = """
-----BEGIN AGE ENCRYPTED FILE-----
...
-----END AGE ENCRYPTED FILE-----
"""

[retention]                        # these are the defaults
daily = 7
weekly = 4
monthly = 12

[[servers]]
id = "home"
address = "me@example.com"         # or a host from your SSH configuration

[[jobs]]
id = "server-apps"                 # part of the file names, so keep it
name = "Server apps"
destination = 'E:\Backups\Server'
google_drive = "copy"              # optional: the Windows app uploads it as well

[jobs.source]
kind = "server"
server = "home"
folder = "/opt/stacks"
exclude = ["music/library"]        # paths inside the folder

[[jobs]]
id = "documents"
name = "Documents"
destination = 'D:\Backups\Documents'
encrypt = false                    # the default is true

[jobs.source]
kind = "local"
folder = 'C:\Users\me\Documents'
```

The server must accept an SSH key without a password prompt, and you must have
connected to it once with `ssh` to confirm its identity.

```sh
sysel sizes server-apps            # how large it would be
sysel run server-apps --rehearse   # read everything, save nothing
sysel run server-apps
sysel list server-apps
sysel pin ARCHIVE                  # never delete this one
sysel verify ARCHIVE --full
sysel restore ARCHIVE NEW_FOLDER
sysel export ARCHIVE FILE.tar      # for putting files back on a Linux server
```

Try a restore before you rely on any backup, including this one.

## More

- [Architecture](docs/ARCHITECTURE.md): how it works and why
- [Security](docs/SECURITY.md): what it protects against, and what not
- [File format](docs/FORMAT.md): opening backups without Sysel
- [Releasing](docs/RELEASING.md): how the installer and its updates are made
- [Contributing](AGENTS.md): conventions and checks, for people and AI tools

[MIT licence](LICENSE)
