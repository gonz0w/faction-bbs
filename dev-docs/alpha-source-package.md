# Local-board alpha source package

## Verify the download

The [source prerelease](https://github.com/gonz0w/faction-bbs/releases/tag/v0.1.0-alpha.1)
was published on December 13, 2026 from
[`e14e511b71d6a5fe5680e3ec8f2bbb628dc78078`](https://github.com/gonz0w/faction-bbs/commit/e14e511b71d6a5fe5680e3ec8f2bbb628dc78078).
Download [faction-bbs-0.1.0-alpha.1-src.tar.gz](https://github.com/gonz0w/faction-bbs/releases/download/v0.1.0-alpha.1/faction-bbs-0.1.0-alpha.1-src.tar.gz)
and its [checksum](https://github.com/gonz0w/faction-bbs/releases/download/v0.1.0-alpha.1/faction-bbs-0.1.0-alpha.1-src.tar.gz.sha256)
into the same directory. The archive is 66,036,936 bytes. Its SHA-256 is

```text
d6884572c1aa5c7a04c1a5d8c3ef63e7daf9984ded1ff44ba45aa925ccb10166
```

```sh
shasum -a 256 -c faction-bbs-0.1.0-alpha.1-src.tar.gz.sha256
```

Expect `OK` before extracting into an empty directory. The digest applies
only to the named release asset. GitHub's automatic archives and the earlier
[PR dry run](https://github.com/gonz0w/faction-bbs/issues/442) have different
packaging or commit metadata. The tagged documentation reflects the review
before publication. See the [release record](https://github.com/gonz0w/faction-bbs/issues/452)
for the final verification.

## Rehearse from the tag

The remaining commands create a local archive from a clean checkout with
the published tag available. They do not create a tag or publish a package.
Git and gzip versions can affect archive bytes. The published package used
Git 2.54.0 and Apple gzip 487.60.2.

Read [the release notes](../CHANGELOG.md#local-board-alpha) and the
[verification matrix](../README.md#what-we-verified). Confirm the workspace
version and license in the tagged manifest with `git show v0.1.0-alpha.1:Cargo.toml`.
The current [Cargo.toml](../Cargo.toml) identifies alpha.2 development source.
The alpha.1 download and verification instructions above remain applicable. The
[source build](evidence/alpha-source-build.md),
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
revision=$(git rev-parse --verify 'v0.1.0-alpha.1^{commit}')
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
for each rehearsal.
Keep the archive and sidecar together. Git records the commit in the tar
header. A merge commit can change the checksum even when the tree is identical.
Recreate and verify the archive for the exact revision selected for release.

The owner decides whether to publish, which revision and tag to use, and
which artifacts to distribute. The source rehearsal grants no authority to
publish, deploy a service or claim production support.
