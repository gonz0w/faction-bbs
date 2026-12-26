"""Stage #566 reply handoff. --live requires isolated-loopback authorization."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from check_invited_news import credentials


def replace_once(path, old, new):
    text = path.read_text()
    if text.count(old) != 1:
        raise ValueError('staging hook drift in ' + path.name)
    path.write_text(text.replace(old, new))


def build(target, live):
    source = Path(__file__).resolve().parent.parent / 'crates/faction-core/tests/article_session'
    staging = Path(tempfile.mkdtemp(prefix='reply566-source-', dir=target))
    for path in source.glob('*.rs'):
        shutil.copyfile(path, staging / path.name)
    with (staging / 'single.rs').open('a') as out:
        out.write('\n#[path = "reply_consent.rs"]\nmod reply_consent;\n')
        if live:
            out.write('\n#[path = "single_tls.rs"]\nmod native;\n')
    with (staging / 'reply_consent.rs').open('a') as out:
        out.write('\n#[path = "reply_handoff.rs"]\npub(super) mod handoff;\n')
    if live:
        with (staging / 'single_tls.rs').open('a') as out:
            out.write('\n#[path = "reply_handoff_tls.rs"]\nmod reply_handoff;\n')
    replace_once(staging / 'reply_consent.rs',
                 '    fn confirm(\n', '    fn authorize(\n')
    replace_once(staging / 'reply_consent.rs',
                 '    ) -> Result<Delivery, Failure> {',
                 '    ) -> Result<(Source, Grant, String), Failure> {')
    replace_once(staging / 'reply_consent.rs',
                 '        let delivery =\n            active\n                .publisher\n                .release(site, Grant(self.offer.post, consent), &active.receipts)?;\n        if delivery.record.wire != self.offer.wire {\n            return Err(Stop);\n        }\n        Ok(delivery)',
                 '        Ok((self.source, Grant(self.offer.post, consent), self.offer.wire))')
    replace_once(staging / 'single.rs',
                 'struct Pending {\n',
                 'struct Pending {\n    reply_source: Option<reply_consent::handoff::SourceBinding>,\n')
    replace_once(staging / 'single.rs',
                 '            session.pending = Some(Pending {\n',
                 '            session.pending = Some(Pending {\n                reply_source: None,\n')
    replace_once(staging / 'single.rs',
                 '        self.check(now)?;\n        let result = (|| {\n            if !(1..=64).contains(&count) {',
                 '        self.check(now)?;\n        reply_consent::handoff::check_source(self, now)?;\n        let result = (|| {\n            if !(1..=64).contains(&count) {')
    root = (source.parent / 'article_session.rs').read_text()
    (staging / 'lib.rs').write_text(root.replace('article_session/model.rs', 'model.rs'))
    output = target / 'work/reader/release'
    command = ['rustc', '+1.96.0', '--edition=2024', '--test', '-D', 'warnings', '-O',
               str(staging / 'lib.rs'), '-L', 'dependency=' + str(output / 'deps')]
    for name in ('rustix', 'faction_terminal', 'faction_core', 'faction_articles'):
        command += ['--extern', name + '=' + str(output / ('lib' + name + '.rlib'))]
    if live:
        command += ['--extern', 'openssl=' + str(output / 'libopenssl.rlib'),
                    '-L', 'native=' + str(Path(os.environ['OPENSSL_DIR']) / 'lib')]
    binary = staging / 'reply-handoff'
    subprocess.run(command + ['-o', str(binary)], check=True, timeout=120)
    print(binary, flush=True)
    return binary


def run(binary, target, live):
    with tempfile.TemporaryDirectory(prefix='reply566-OWNED-', dir=target) as directory:
        if live:
            for side in ('owner', 'subscriber'):
                credentials(Path(directory), side)
        filters = [('single::reply_consent::', 12), ('single::tests::', 14)]
        if live:
            filters += [('single::native::', 14)]
        for test_filter, count in filters:
            result = subprocess.run([binary, test_filter, '--test-threads=1'],
                                    env=dict(os.environ, TMPDIR=directory,
                                             PAIRED_PULL_FIXTURES=directory),
                                    capture_output=True, text=True, timeout=120)
            print(result.stdout, end='')
            print(result.stderr, end='')
            expected = f'test result: ok. {count} passed; 0 failed; 0 ignored;'
            if result.returncode or expected not in result.stdout:
                raise RuntimeError('reply handoff contracts failed or absent')
    if Path(directory).exists():
        raise RuntimeError('fixture cleanup failed')
    print('Private boards and certificates removed; staged executed source retained')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--target', type=Path, required=True)
    parser.add_argument('--live', action='store_true')
    parser.add_argument('--compile-only', action='store_true')
    args = parser.parse_args()
    os.umask(0o077)
    target = args.target.resolve(strict=True)
    if args.target.is_symlink() or target.stat().st_mode & 0o077 or (target / 'OWNED').read_bytes() != b'566\n':
        raise ValueError('private #566 owned target required')
    binary = build(target, args.live)
    if not args.compile_only:
        run(binary, target, args.live)


if __name__ == '__main__':
    main()
