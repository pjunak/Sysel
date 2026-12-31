# Sysel

Sysel (Czech for ground squirrel, an animal that lives on what it stored) is a
small backup tool for one person with a computer and a server. Once a day it
fetches a folder from the server over SSH, or packs a local one. It encrypts the
result, checks it, and keeps a sensible number of old copies.

It is made for its author's own setup, but nothing about that setup is built in.
If yours is similar, you are welcome to it.

> **Status: early.** The engine, its command line and the Windows app work. Until
> there is a [release](https://github.com/pjunak/sysel/releases), you have to build
> it yourself.

## What it does

- **Nothing to install on the server.** It needs SSH and Python 3.7 or later.
- **Databases are safe to copy while in use.** Every SQLite database is saved as
  a consistent snapshot and checked. Others can be dumped by a command that you
  set to run first.
- **Encrypted before it reaches the disk**, separately for each backup if you
  like. Only your password opens the backups, and it is never stored.
- **Complete or not there.** An archive gets its final name only after it has
  been read back and compared. Old copies are deleted only after that.
- **Says what is missing.** Files that could not be read are listed, not hidden.
- **No lock-in.** Archives are ordinary `tar`, `zstd` and `age` files.
  [Opening them without Sysel](docs/FORMAT.md) takes one command.

Every backup is a full copy. That is simple and robust, but it suits gigabytes,
not terabytes. For more than that, use [restic](https://restic.net) or
[Borg](https://www.borgbackup.org).

## Try it

You need [Rust](https://rustup.rs), whose right version installs itself, and for
the app also [Node.js](https://nodejs.org).

### On Windows, with the app

```sh
cd crates/sysel-app/ui
npm ci
npm run build
cd ../../..
cargo build --release
target/release/sysel-app
```

It leads you to the first backup: what to save, how to reach your server, where to
put the backups, and the password that opens them. Save that password in a password
manager and on paper. **Without it, nobody can open the encrypted backups.** After
that, Sysel lives in the tray.

### On the command line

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
