"""Sysel's half on the server.

Sysel sends this file to `python3` over SSH each time. Nothing is installed.
It writes a tar archive of one folder to standard output and messages to
standard error. Its last entry is a report, which proves that the archive is
complete. It can also only add up the sizes of the files, as JSON.

It needs Python 3.7 or later and only the standard library. It never changes the
folder. Database snapshots are made in a private temporary folder that is
removed at the end.

Sysel puts one line before this file: REQUEST = "<base64 of a JSON object>".
"""

import base64
import contextlib
import errno
import io
import json
import os
import shutil
import signal
import stat
import subprocess
import sys
import tarfile
import tempfile
import time

VERSION = 1
REPORT_NAME = ".sysel-report.json"
SQLITE_MAGIC = b"SQLite format 3\0"
# Files that belong to a SQLite database. A snapshot already includes them.
SQLITE_COMPANIONS = ("-wal", "-shm", "-journal")
# Python has names for these only since 3.11.
SQLITE_BUSY = 5
SQLITE_LOCKED = 6
# How long to wait for another program to unlock a database.
LOCK_SECONDS = 10
# Most paths that the report names. Beyond that, only the totals grow.
MAX_LISTED = 200


# Exit code that tells Sysel that trying again may help (EX_TEMPFAIL).
TEMPORARY = 75


class Failure(Exception):
    """The backup cannot go on. The text is shown to the user."""

    code = 1


class TemporaryFailure(Failure):
    """The backup cannot go on now, but may work later."""

    code = TEMPORARY


class Report:
    """Collects what the last entry of the archive will say."""

    def __init__(self):
        self.files = 0
        self.databases = 0
        self.skipped_total = 0
        self.skipped = []
        self.warnings = []

    def skip(self, path, reason):
        self.skipped_total += 1
        if len(self.skipped) < MAX_LISTED:
            self.skipped.append({"path": printable(path), "reason": reason})

    def warn(self, path, reason):
        if len(self.warnings) < MAX_LISTED:
            self.warnings.append({"path": printable(path), "reason": reason})

    def to_json(self):
        return json.dumps(dict(vars(self), version=VERSION)).encode("ascii")


def printable(path):
    """Linux file names are bytes. Make them valid text for the report."""
    return path.encode("utf-8", "surrogateescape").decode("utf-8", "replace")


def explain(error):
    return error.strerror or type(error).__name__


def open_file(path):
    """Opens a regular file for reading, or returns None for anything else.

    A link that replaced the file a moment ago is not followed, and a pipe
    cannot block the backup.
    """
    flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC
    descriptor = os.open(path, flags)
    if not stat.S_ISREG(os.fstat(descriptor).st_mode):
        os.close(descriptor)
        return None
    return os.fdopen(descriptor, "rb")


def is_database(path):
    try:
        with open_file(path) or io.BytesIO() as file:
            return file.read(len(SQLITE_MAGIC)) == SQLITE_MAGIC
    except OSError:
        return False


class Archive:
    """Writes one folder to a tar stream."""

    def __init__(self, tar, root, exclude, scratch):
        self.tar = tar
        self.root = root
        self.exclude = {path.strip("/") for path in exclude}
        self.scratch = scratch  # None if databases are copied like other files
        self.report = Report()

    def add_folder(self, relative=""):
        """Adds everything below `relative`, in a stable order."""
        try:
            with os.scandir(os.path.join(self.root, relative)) as entries:
                entries = sorted(entries, key=lambda entry: entry.name)
        except FileNotFoundError:
            return  # Removed since its parent was listed.
        except OSError as error:
            self.report.skip(relative or ".", explain(error))
            return

        folders, files = [], []
        for entry in entries:
            path = os.path.join(relative, entry.name)
            if path in self.exclude or self.is_scratch(entry.path):
                continue
            if entry.is_symlink():
                self.add_as_is(path)
            elif entry.is_dir(follow_symlinks=False):
                folders.append(path)
            elif entry.is_file(follow_symlinks=False):
                files.append(path)
            # Sockets, pipes and devices have no contents to save.

        self.add_files(files)
        for path in folders:
            self.add_as_is(path)
            self.add_folder(path)

    def is_scratch(self, path):
        return self.scratch is not None and os.path.realpath(path) == self.scratch

    def add_files(self, files):
        databases = set()
        if self.scratch is not None:
            databases = {p for p in files if is_database(os.path.join(self.root, p))}
        companions = {db + end for db in databases for end in SQLITE_COMPANIONS}
        for path in files:
            if path in databases:
                self.add_database(path, companions.intersection(files))
            elif path not in companions:
                self.add_file(path)

    def add_as_is(self, path):
        """Adds a folder entry or a symbolic link, without following it."""
        try:
            info = self.tar.gettarinfo(os.path.join(self.root, path), path)
        except FileNotFoundError:
            return  # Removed since the folder was listed.
        except OSError as error:
            self.report.skip(path, explain(error))
            return
        if info is not None:  # None: it became a socket.
            self.tar.addfile(info)

    def add_file(self, path):
        if path == REPORT_NAME:
            self.report.skip(path, "Sysel uses this name itself")
            return
        try:
            file = open_file(os.path.join(self.root, path))
        except FileNotFoundError:
            return  # Removed since the folder was listed.
        except OSError as error:
            if error.errno != errno.ELOOP:  # ELOOP: it became a link.
                self.report.skip(path, explain(error))
            return
        if file is not None:
            with file:
                self.add_open_file(file, path)

    def add_open_file(self, file, path, like=None):
        """Adds the contents of `file`, with the owner and times of `like`."""
        info = self.tar.gettarinfo(arcname=path, fileobj=like or file)
        # A second name for the same file would become a hard link. Store the
        # contents again, so that every file can be restored on its own.
        info.type = tarfile.REGTYPE
        info.linkname = ""
        info.size = os.fstat(file.fileno()).st_size
        reader = ExactReader(file, info.size, path)
        self.tar.addfile(info, reader)
        self.report.files += 1
        if reader.problem is not None:
            self.report.skip(path, "saved only in part: " + reader.problem)

    def add_database(self, path, companions):
        full_path = os.path.join(self.root, path)
        snapshot = os.path.join(self.scratch, "snapshot")
        try:
            problem = take_snapshot(full_path, snapshot, self.scratch)
            if problem is None:
                try:
                    with open(snapshot, "rb") as file, open(full_path, "rb") as like:
                        self.add_open_file(file, path, like)
                    self.report.databases += 1
                except FileNotFoundError:
                    pass  # The database was deleted in the meantime.
                return
        finally:
            remove(snapshot)
        # A damaged database must not stop every other backup. Save the files as
        # they are and say so.
        self.report.warn(path, "copied without a snapshot: " + problem)
        self.add_file(path)
        for end in SQLITE_COMPANIONS:
            if path + end in companions:
                self.add_file(path + end)

    def add_report(self):
        data = self.report.to_json()
        info = tarfile.TarInfo(REPORT_NAME)
        info.size = len(data)
        info.mode = 0o600
        info.mtime = int(time.time())
        self.tar.addfile(info, io.BytesIO(data))


class ExactReader:
    """Reads as many bytes as the archive was told to expect.

    A file that grows is cut at the size it had. One that shrinks would corrupt
    the archive, so it stops the backup, which Sysel then tries again. If the disk
    fails, zeros take the place of the rest, since trying again would not help and
    the other files still matter.
    """

    def __init__(self, file, size, path):
        self.file = file
        self.remaining = size
        self.path = path
        self.problem = None

    def read(self, size=-1):
        if size < 0 or size > self.remaining:
            size = self.remaining
        data = b""
        if self.problem is None:
            try:
                data = self.file.read(size)
            except OSError as error:
                self.problem = explain(error)
        if self.problem is not None:
            data = bytes(size)
        elif len(data) < size:
            raise TemporaryFailure("%s became shorter while it was read" % printable(self.path))
        self.remaining -= len(data)
        return data


def measure(root, exclude):
    """Adds up the sizes of all files, in total and for each folder at the top."""
    exclude = {path.strip("/") for path in exclude}
    total = {"bytes": 0, "files": 0, "unreadable": 0}
    folders = {}
    waiting = [""]
    while waiting:
        relative = waiting.pop()
        try:
            with os.scandir(os.path.join(root, relative)) as entries:
                entries = list(entries)
        except FileNotFoundError:
            continue  # Removed since its parent was listed.
        except OSError:
            total["unreadable"] += 1
            continue
        for entry in entries:
            path = os.path.join(relative, entry.name)
            if path in exclude:
                continue
            try:
                if entry.is_dir(follow_symlinks=False):
                    waiting.append(path)
                    if not relative:
                        folders[path] = {"name": printable(path), "bytes": 0, "files": 0}
                elif entry.is_file(follow_symlinks=False):
                    size = entry.stat(follow_symlinks=False).st_size
                    folder = folders.get(path.split("/")[0]) if relative else None
                    for sums in (total, folder):
                        if sums is not None:
                            sums["bytes"] += size
                            sums["files"] += 1
            except OSError:
                pass  # Removed since the folder was listed.
    return dict(total, folders=list(folders.values()))


def take_snapshot(database, snapshot, scratch):
    """Writes a consistent copy of a live SQLite database to `snapshot`.

    Returns None, or why it did not work.
    """
    try:
        import sqlite3
    except ImportError:
        return "Python has no SQLite support on this server"

    remove(snapshot)
    try:
        done = leaves_no_trace(database)
        if done:
            copy_with_sqlite(sqlite3, database, snapshot, read_only=True)
    except sqlite3.OperationalError:
        # Reading a live database can need write access next to it, which we lack
        # for one that belongs to another user.
        done = False
    except (OSError, sqlite3.Error) as error:
        return str(error)

    if not done:
        # Snapshot a stable copy instead.
        stable = os.path.join(scratch, "copy")
        try:
            if not copy_while_unchanged(database, stable):
                return "it never stopped changing"
            remove(snapshot)
            copy_with_sqlite(sqlite3, stable, snapshot, read_only=False)
        except (OSError, sqlite3.Error) as error:
            return str(error)
        finally:
            for end in ("",) + SQLITE_COMPANIONS:
                remove(stable + end)

    connection = sqlite3.connect(snapshot)
    try:
        result = connection.execute("PRAGMA quick_check(1)").fetchone()[0]
        return None if result == "ok" else "it is damaged: " + str(result)
    except sqlite3.Error as error:
        return str(error)
    finally:
        connection.close()


def leaves_no_trace(database):
    """Whether SQLite can read a database without creating files next to it.

    One with a write-ahead log needs `-wal` and `-shm`. If no program has it open,
    they are missing, and SQLite would create them and leave them there.
    """
    with open(database, "rb") as file:
        versions = file.read(20)[18:]
    return 2 not in versions or all(os.path.exists(database + end) for end in ("-wal", "-shm"))


def copy_with_sqlite(sqlite3, source, target, read_only):
    quoted = source.replace("%", "%25").replace("?", "%3f").replace("#", "%23")
    uri = "file:%s?mode=%s" % (quoted, "ro" if read_only else "rw")

    def give_up_if_locked(status, _remaining, _total):
        # Python would try again forever, and some programs never let go.
        if status in (SQLITE_BUSY, SQLITE_LOCKED):
            raise sqlite3.OperationalError("another program has locked it")

    origin = sqlite3.connect(uri, uri=True, timeout=LOCK_SECONDS)
    try:
        copy = sqlite3.connect(target)
        try:
            origin.backup(copy, progress=give_up_if_locked)
        finally:
            copy.close()
    finally:
        origin.close()


def copy_while_unchanged(database, target):
    """Copies a database and its logs, making sure that none changed meanwhile."""
    ends = ("", "-wal", "-journal")

    def state():
        result = []
        for end in ends:
            try:
                info = os.stat(database + end)
                result.append((info.st_size, info.st_mtime_ns))
            except FileNotFoundError:
                result.append(None)
        return result

    for _ in range(20):
        before = state()
        for end in ends:
            remove(target + end)
            try:
                shutil.copyfile(database + end, target + end)
            except FileNotFoundError:
                if not end:
                    raise
        if state() == before:
            return True
        time.sleep(0.5)
    return False


def remove(path):
    try:
        os.unlink(path)
    except FileNotFoundError:
        pass


def run_before(command):
    """Runs the user's command. Its output must not get into the archive."""
    result = subprocess.run(
        command, shell=True, stdin=subprocess.DEVNULL, stdout=sys.stderr.fileno()
    )
    if result.returncode != 0:
        raise Failure("the command to run first failed (exit code %d)" % result.returncode)


def private_folder():
    """A temporary folder in the home folder, as /tmp is often small."""
    home = os.path.expanduser("~")
    place = home if os.access(home, os.W_OK) else None
    return tempfile.TemporaryDirectory(prefix=".sysel-", dir=place)


def main(request, output):
    if request["version"] != VERSION:
        raise Failure("the two halves of Sysel do not match")
    root = request["folder"]
    if not os.path.isdir(root):
        raise Failure("there is no folder %s" % root)
    if not os.access(root, os.R_OK | os.X_OK):
        raise Failure("no permission to read %s" % root)
    if request["action"] == "measure":
        output.write(json.dumps(measure(root, request["exclude"])).encode("ascii"))
        output.flush()
        return
    if request["before"]:
        run_before(request["before"])

    # Without snapshots, nothing at all is written on the server.
    snapshots = request["sqlite_snapshots"]
    with private_folder() if snapshots else contextlib.nullcontext() as scratch:
        if scratch is not None:
            scratch = os.path.realpath(scratch)
        with tarfile.open(
            fileobj=output,
            mode="w|",
            format=tarfile.PAX_FORMAT,
            encoding="utf-8",
            errors="surrogateescape",
        ) as tar:
            archive = Archive(tar, root, request["exclude"], scratch)
            archive.add_folder()
            archive.add_report()
    output.flush()


def stop(_signal, _frame):
    # Leaving through an exception removes the temporary folder.
    sys.exit(1)


if __name__ == "__main__":
    for number in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(number, stop)
    try:
        main(json.loads(base64.b64decode(REQUEST)), sys.stdout.buffer)  # noqa: F821
    except Failure as failure:
        print(failure, file=sys.stderr)
        sys.exit(failure.code)
    except BrokenPipeError:
        # Sysel hung up. Keep Python from complaining about it once more.
        os.dup2(os.open(os.devnull, os.O_WRONLY), sys.stdout.fileno())
        sys.exit(1)
