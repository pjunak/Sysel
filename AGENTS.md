# Sysel

Small backup tool: a Rust engine, a command line and a Windows tray app.
A personal project that other people may use. It holds copies of private data, so
keep that safe first, then favour simple, clear code.

## Read by task

| Task | Read |
|---|---|
| Product, settings, commands | [README](README.md) |
| Any change to the engine | [Architecture](docs/ARCHITECTURE.md) |
| Encryption, SSH, restoring, anything from outside | [Security](docs/SECURITY.md) |
| Names, manifest, report, archive layers | [File format](docs/FORMAT.md) |
| Versions, the installer, the signing key | [Releasing](docs/RELEASING.md) |

## Invariants

- Never delete or replace a good backup before a newer one is complete and checked.
- An archive with its final name is complete. Anything unfinished ends in
  `.partial` and is removed.
- Never write an unencrypted archive for a job that asks for encryption.
- The recovery key is stored only locked with the user's password. The open key and
  the password never get into the settings, a log, an error or a command line.
- An update is installed only when the user clicks, only if it is signed for
  exactly the version announced, and never while a backup, a restore or a trial is
  running. The owner has the signing key, and GitHub has it as a secret for the
  release workflow: never ask for it, show it, or use it anywhere else.
- Never accept an SSH host key, or switch off a check, on the user's behalf.
- What could not be backed up is always reported.
- Old backups must stay readable. Change a format only with a new version number.
- Nothing about one person's setup belongs in the code.

## Conventions

- `sysel-core` has no interface and prints nothing.
- `unsafe` is allowed only for the full-screen check in `sysel-app`.
- Return errors. `unwrap`, `expect` and `panic!` are for tests only.
- Write error messages for the user: what happened, and what to do.
- Every public item has a doc comment. Comments explain why, not what.
- `agent.py` runs on other people's servers: Python 3.7, standard library only,
  and it never changes the folder that it reads.
- In the window, pages contain no styling: use the parts in `components.tsx`, and
  colours only from the top of `styles.css`.
- Add a dependency only if it clearly beats a few lines of code.
- Name tests after the behaviour they check.

## Checks

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo deny check
```

The app contains its window, so build that first. In `crates/sysel-app/ui`:

```sh
npm ci
npm test
npm run build                      # also checks the types
npm run dev                        # the window in a browser, with made-up data
```

CI runs them on Linux and Windows. The tests in `crates/sysel-core/tests/` run the
real `agent.py` and need `python3`; they do not run on Windows.

Never commit backups, keys or settings. Commit after the checks pass. Push,
release or run a backup against a real server only with the owner's approval.
