import ctypes
import errno
import fcntl
import os
from pathlib import Path
import shutil
import struct
import sys
import uuid

BTRFS_IOC_SNAP_CREATE_V2 = 0x50009417
BTRFS_IOC_SUBVOL_CREATE_V2 = 0x50009418
BTRFS_IOC_SNAP_DESTROY_V2 = 0x5000943F
AT_FDCWD = -100
RENAME_EXCHANGE = 2


def subvolume(parent, name, command, source=0):
    args = bytearray(4096)
    struct.pack_into("=q48x4040s", args, 0, source, name.encode())
    fd = os.open(parent, os.O_RDONLY | os.O_DIRECTORY)
    try:
        fcntl.ioctl(fd, command, args)
    except OSError as e:
        if e.errno == errno.ENOTTY:
            sys.exit("Sparca requires a writable Btrfs cache root on this device")
        raise
    finally:
        os.close(fd)


def snapshot(source, dest):
    if source is None:
        subvolume(dest.parent, dest.name, BTRFS_IOC_SUBVOL_CREATE_V2)
    else:
        fd = os.open(source, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
        try:
            subvolume(dest.parent, dest.name, BTRFS_IOC_SNAP_CREATE_V2, fd)
        finally:
            os.close(fd)


def remove(path):
    if not path.exists():
        return
    try:
        subvolume(path.parent, path.name, BTRFS_IOC_SNAP_DESTROY_V2)
    except PermissionError:
        shutil.rmtree(path)


def replace(source, dest):
    if dest.exists():
        tmp = dest.with_name("exchange")
        snapshot(source, tmp)
        libc = ctypes.CDLL(None, use_errno=True)
        if libc.renameat2(AT_FDCWD, bytes(tmp), AT_FDCWD, bytes(dest), RENAME_EXCHANGE):
            error = ctypes.get_errno()
            remove(tmp)
            raise OSError(error, "exchange cache snapshots")
        return tmp
    snapshot(source, dest)


namespace, action, key, workspace, origin = sys.argv[1:]
root = Path("/store") / namespace
root.mkdir(mode=0o700, exist_ok=True)
retired = root / "retired"
retired.mkdir(exist_ok=True)
work = root / workspace
current = root / key
generation = root / (key + ".epoch")
epoch = root / (workspace + ".epoch")
trash = None
with (root / "lock").open("a") as lock:
    fcntl.flock(lock, fcntl.LOCK_EX)
    exchange = root / "exchange"
    if exchange.exists():
        exchange.rename(retired / uuid.uuid4().hex)
    if action == "clone" and not generation.exists():
        generation.write_text(uuid.uuid4().hex)
    if action == "clone":
        trash = replace(current if current.exists() else None, work)
        epoch.write_text(generation.read_text())
    elif action == "publish":
        if epoch.exists() and generation.exists() and epoch.read_text() == generation.read_text():
            trash = replace(work, current)
    elif action == "propose":
        source = root / origin
        trash = replace(source, current)
        generation.write_text((root / (origin + ".epoch")).read_text())
    elif action == "copy":
        source = root / origin
        valid = True
        if origin.startswith("proposal-"):
            original = root / (workspace + ".epoch")
            valid = original.exists() and original.read_text() == (root / (origin + ".epoch")).read_text()
        if source.exists() and valid and source != current:
            trash = replace(source, current)
    elif action == "discard":
        epoch.unlink(missing_ok=True)
        trash = work
    elif action in ("clear", "delete"):
        generation.unlink(missing_ok=True)
        if current.exists():
            trash = current
    else:
        sys.exit("Unknown cache operation")
    if trash and trash.exists():
        trash.rename(retired / uuid.uuid4().hex)
with (root / "cleanup").open("a") as cleanup:
    try:
        fcntl.flock(cleanup, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        sys.exit(0)
    for path in retired.iterdir():
        remove(path)
