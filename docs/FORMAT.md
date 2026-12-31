# File format

A backup is two files:

| File | Contents |
|---|---|
| `apps_20261231T190000Z.tar.zst.age` | The archive. Without encryption, the name ends in `.tar.zst`. |
| `apps_20261231T190000Z.tar.zst.age.json` | The manifest: size, checksum and counts. |

The first part of the name is the job's `id`. The second is when the backup
started, in UTC.

Next to encrypted backups is also `sysel-key-1f0c9a7be254.age`, the recovery key,
locked with the password. The middle of the name is the start of the SHA-256 of
the public key, so different keys do not replace each other.

## Opening one without Sysel

You need [age](https://age-encryption.org) 1.3 or later,
[zstd](https://github.com/facebook/zstd) and `tar`. `age` asks for the password.
List or extract the contents:

```sh
age -d -i sysel-key-1f0c9a7be254.age apps_20261231T190000Z.tar.zst.age | zstd -d | tar -tv
age -d -i sysel-key-1f0c9a7be254.age apps_20261231T190000Z.tar.zst.age | zstd -d | tar -x -C new-folder
```

If you have the recovery key itself, put it in a file and use that after `-i`.
Delete the file afterwards.

For an archive that is not encrypted, leave out `age`:

```sh
zstd -dc apps_20261231T190000Z.tar.zst | tar -x -C new-folder
```

Run `tar` with `sudo` on a Linux server to restore the owners of the files too.

## Inside

The layers, from the outside in:

1. **age**, for one hybrid post-quantum recipient (`age1pq1…`).
2. **zstd**, one frame with a content checksum.
3. **tar**, with paths relative to the folder that was backed up.

The last entry of the tar is `.sysel-report.json`. It is written after all files,
so its presence proves that the archive is complete:

| Field | Meaning |
|---|---|
| `version` | `1` |
| `files` | Number of regular files, without the report |
| `databases` | How many of them are database snapshots |
| `skipped_total` | Files and folders that could not be read, or only in part. The rest of such a file is zeros |
| `skipped` | The first 200 of those, each with `path` and `reason` |
| `warnings` | Files that were saved, but not as a snapshot or without their date, in the same form |

An archive from a server keeps owners, permissions and symbolic links. Files with
several hard links are stored once for each name. Sockets, pipes and devices are
left out. For an archive of a local folder, links are left out and reported.

A database snapshot has the path of the original and already includes its `-wal`,
`-shm` and `-journal` files, so those are not in the archive.

## Manifest

| Field | Meaning |
|---|---|
| `version` | `1` |
| `size`, `sha256` | Size and SHA-256 of the archive file |
| `content_size` | Size of the tar inside |
| `files`, `databases`, `skipped` | Counts from the report |
| `pinned` | If `true`, Sysel never deletes this backup. `sysel pin` sets it |

The archive can be opened without the manifest. Sysel does not list such an
archive as a backup, and never deletes it.
