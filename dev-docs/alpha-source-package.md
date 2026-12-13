# Rehearse the local-board alpha source package

Use a clean Git checkout to prepare the **unreleased** `0.1.0-alpha.1` source
candidate. This procedure produces a local archive and a SHA-256 sidecar.
It does not create a tag or publish a package.

## Check the candidate

Read [the release notes](../CHANGELOG.md#unreleased) and the
[verification matrix](../README.md#what-we-verified). Confirm the workspace
version and license in [Cargo.toml](../Cargo.toml). The [source build](evidence/alpha-source-build.md),
[NetBSD installation](evidence/alpha-netbsd-install.md) and
[stopped recovery](evidence/alpha-netbsd-recovery.md) used source revision
`bb42c3f1dbbd85b1da2cd76b07e73872de88f165`.

From the repository root, use Git, gzip, tar, shasum and Python 3.10+.
Run each block in the same shell. Stop on any error. The first command
should print nothing. Review the diff for documentation changes only.
If code, build inputs or deployment files differ, recheck the affected
claims before using the earlier evidence.

```sh
git status --porcelain
revision=$(git rev-parse --verify HEAD)
git diff --name-status bb42c3f1dbbd85b1da2cd76b07e73872de88f165 "$revision"
```

## Make and verify the archive

Use a fresh private output directory outside the repository. The archive
contains tracked files at its root, including optional source and historical
evidence. Extract into an empty directory. The package includes lockfiles.
Cargo still needs the locked dependencies in its cache or access to fetch them.

```sh
out=$(mktemp -d)
name=faction-bbs-0.1.0-alpha.1-src.tar.gz
git archive --format=tar --output="$out/source.tar" "$revision"
gzip -n -c "$out/source.tar" > "$out/$name"
(
    set -e
    cd "$out"
    shasum -a 256 "$name" > "$name.sha256"
    shasum -a 256 -c "$name.sha256"
    mkdir source
    tar -xzf "$name" -C source
    cd source
    PYTHONDONTWRITEBYTECODE=1 python3 tools/check_repository.py
    PYTHONDONTWRITEBYTECODE=1 python3 tools/check_evidence_sources.py
)
```

Expect an `OK` checksum and both checks to pass. A digest checks bytes.
It does not authenticate a publisher. Before accepting the package, compare
the archive entries and extracted files with `git ls-tree -r "$revision"`.
Check every tracked blob and executable bit. Reject extra or missing files,
unsafe paths, local state, VM images, build outputs and private keys.
Include the root [license](../LICENSE), third-party notices and licenses,
original themes, native helpers, installer and NetBSD templates. The two
tracked test CA certificates are public fixtures.

Record the full commit, filename, byte count, checksum and inventory results
in the [candidate review](https://github.com/gonz0w/faction-bbs/issues/442).
Keep the archive and sidecar together. Git records the commit in the tar
header. A merge commit can change the checksum even when the tree is identical.
Recreate and verify the archive for the exact revision selected for release.

The owner decides whether to publish, which revision and tag to use, and
which artifacts to distribute. The source rehearsal grants no authority to
publish, deploy a service or claim production support.
