"""Point-in-time, read-only capacity preflight for the native isolation build.

Not a quota or reservation. No outputs are created, deleted or truncated here.
"""
import argparse
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys

from storage_vendor.storage_guard import allocated_bytes, check_capacity, git_output

GIB = 1024 ** 3


def add_arguments(parser):
    parser.add_argument('--storage-peak-bytes', type=int, default=2 * GIB,
                        help='conservative additional peak per output filesystem (default: 2 GiB)')
    parser.add_argument('--storage-reserve-bytes', type=int, default=200 * GIB,
                        help='positive reserve per filesystem; changing it needs workload review (default: 200 GiB)')
    parser.add_argument('--storage-output', type=Path, action='append', default=[],
                        help='additional generated-output directory to include; repeat as needed')


def output_roots(repo, outputs):
    """Include explicit roots and default Cargo targets in registered worktrees."""
    roots = list(outputs)
    entries = git_output(repo, 'worktree', 'list', '--porcelain', '-z').split(b'\0\0')
    for entry in entries:
        fields = entry.split(b'\0')
        if not fields[0]:
            continue
        if not fields[0].startswith(b'worktree '):
            raise ValueError('unrecognized Git worktree record')
        work = Path(os.fsdecode(fields[0][9:]))
        try:
            work.stat()
        except FileNotFoundError:
            if any(field.startswith(b'prunable ') for field in fields):
                continue
            raise ValueError(f'registered worktree unavailable: {work}')
        if not work.is_dir():
            raise ValueError(f'registered worktree is not a directory: {work}')
        # Tracked manifests cover current experiments and retained historical builds.
        # No source/input bytes are included in the output measurement.
        roots.append(work / 'target')
        for raw in git_output(work, 'ls-files', '-z', '*Cargo.toml').split(b'\0'):
            if not raw:
                continue
            manifest = Path(os.fsdecode(raw))
            if manifest.is_absolute() or '..' in manifest.parts:
                raise ValueError('Cargo manifest path escaped worktree')
            if manifest.name == 'Cargo.toml':
                roots.append(work / manifest.parent / 'target')
    canonical = sorted({Path(root).resolve() for root in roots}, key=lambda p: (len(p.parts), str(p)))
    result = []
    for root in canonical:
        if not any(root.is_relative_to(parent) for parent in result):
            result.append(root)
    return result


def reject_output_aliases(root, device):
    """Refuse descendants that could redirect writes outside measured capacity."""
    pending = [root]
    while pending:
        path = pending.pop()
        info = path.lstat()
        if stat.S_ISLNK(info.st_mode):
            raise ValueError(f'output descendant symlink is not measurable: {path}')
        if info.st_dev != device:
            raise ValueError(f'nested output filesystem needs an explicit root: {path}')
        if stat.S_ISDIR(info.st_mode):
            pending.extend(path.iterdir())


def measure(root):
    """Missing output counts zero; inspect its existing ancestor for disk capacity."""
    root = Path(root)
    try:
        info = root.stat()
    except FileNotFoundError:
        ancestor = root.parent
        while True:
            try:
                info = ancestor.stat()
                break
            except FileNotFoundError:
                if ancestor == ancestor.parent:
                    raise
                ancestor = ancestor.parent
        if not ancestor.is_dir():
            raise ValueError(f'output ancestor is not a directory: {ancestor}')
        return info.st_dev, 0, shutil.disk_usage(ancestor).free
    reject_output_aliases(root, info.st_dev)
    return info.st_dev, allocated_bytes([root]), shutil.disk_usage(root).free


def preflight(repo, outputs, *, budget=20 * GIB, peak=2 * GIB, reserve=200 * GIB):
    if any(type(value) is not int or value <= 0 for value in (budget, peak, reserve)):
        raise ValueError('storage budget, peak and reserve must be positive integer bytes')
    filesystems = {}
    for root in output_roots(repo, outputs):
        device, used, free = measure(root)
        group = filesystems.setdefault(device, [0, free])
        group[0] += used
        group[1] = min(group[1], free)
    # Charge the full conservative peak to every filesystem, including registered
    # targets not selected for this build. The global output budget never resets
    # just because the outputs or worktrees live on different devices.
    total = sum(used for used, _ in filesystems.values())
    total_peak = peak * len(filesystems)
    if total + total_peak > budget:
        raise ValueError(f'aggregate storage output budget exceeded: {total} allocated + {total_peak} peak > {budget} bytes')
    for device, (used, free) in filesystems.items():
        problems = check_capacity(used, free, peak, budget, reserve)
        if problems:
            raise ValueError(f'storage filesystem {device}: ' + '; '.join(problems))
    print(f'Storage preflight: {total} allocated output bytes, {len(filesystems)} filesystems, '
          f'{peak} peak bytes per filesystem, {budget} aggregate budget, {reserve} reserve. '
          'Point-in-time check only; no quota or reservation.')


def require_capacity(repo, outputs, args):
    try:
        preflight(repo, [*outputs, *args.storage_output], peak=args.storage_peak_bytes,
                  reserve=args.storage_reserve_bytes)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(f'storage preflight refused: {error}') from error


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--repo', type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument('--output', type=Path, action='append', required=True)
    add_arguments(parser)
    args = parser.parse_args()
    require_capacity(args.repo, args.output, args)


if __name__ == '__main__':
    main()
