# Native build storage preflight

`tools/build_isolation.py` checks capacity before it creates its output directory
or invokes C/Cargo. The check includes its explicit output and Cargo target paths,
plus default `target` directories next to tracked Cargo manifests in every present
registered worktree. It skips only missing worktrees marked prunable by Git. It
does not prune them. Historical source snapshots and their input bytes stay intact.

The defaults are a **20 GiB aggregate allocated-output budget**, a conservative
**2 GiB additional peak per filesystem**, and **200 GiB free reserve per filesystem**.
The full peak is charged to every measured filesystem and to the aggregate budget.
The reserve is not reduced for small disks. A smaller native guest therefore
refuses by default. Review a positive workload-specific `--storage-reserve-bytes`
value before using that explicit override. Review the expected additional demand
before setting `--storage-peak-bytes`; there is no environment bypass or budget
increase switch.

Add other known generated-output locations with repeated `--storage-output DIR`.
An explicit external target, including a symlink to another volume, is resolved
and measured on its actual filesystem. Overlapping roots count once. Each root's
hard links count once by device/inode; hard links shared between separate roots can
be conservatively counted twice. The check measures allocated blocks, not logical
file length; clone/shared-block accounting is filesystem-dependent. Symlink descendants and nested mounts
in an existing output root cause refusal rather than silent undercounting.
Only explicitly supplied or discovered root symlinks are resolved; the check
never follows aliases inside generated trees.

For other authorized build commands, a separate read-only preflight is available:

```sh
python3 -B tools/build_storage.py --output target --output build
```

This command does not launch a build. It also accepts the `--storage-*` arguments
above. A passing result is **not a quota, reservation or concurrency lock**. The
point-in-time measurements can become stale, and a compiler can exceed its peak
estimate. Stop and review capacity when the budget is insufficient; no output is
deleted automatically and retained evidence is not a cleanup candidate by default.

Coverage is limited to the isolation build entry, explicit additional paths and
tracked-manifest default Cargo target locations in registered worktrees. Direct
Cargo calls, other native/reference build wrappers, custom Cargo configuration,
`CARGO_TARGET_DIR` used by other producers, unregistered worktrees, arbitrary
external output, compiler temporary files and unrelated processes are not
intercepted. Their owners must declare output locations and run an appropriate
preflight before generation. No blanket host quota is claimed.

Storage measurement, Git discovery or capacity errors refuse before build-side
allocation. Existing inputs, Git history, old evidence hashes and paused playground
state are never changed. The immutable helper and its BSD-3-Clause license are
pinned in [storage helper provenance](../tools/storage_vendor/SOURCE.md), separately
from the retained Agent Temper method bundle.

Tiny host checks use only marked disposable fixtures and mocked compiler calls:

```sh
python3 -B -m unittest discover -s tools -p test_build_storage.py
python3 -B tools/check_repository.py
python3 -B tools/check_evidence_sources.py
```

These source checks do not qualify a native NetBSD build or resume product work.
Required remote checks and separate review remain mandatory for integration.
