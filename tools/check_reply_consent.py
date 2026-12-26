"""Build and run #564's offline separate-reply consent contracts."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--target', required=True, type=Path)
    args = parser.parse_args()
    os.umask(0o077)
    target = args.target.resolve(strict=True)
    if (args.target.is_symlink() or target.stat().st_mode & 0o077
            or (target / 'OWNED').read_bytes() != b'564\n'):
        raise ValueError('private #564 owned target required')
    repository = Path(__file__).resolve().parent.parent
    source = repository / 'crates/faction-core/tests/article_session'
    staging = Path(tempfile.mkdtemp(prefix='reply564-source-', dir=target))
    for path in source.glob('*.rs'):
        shutil.copyfile(path, staging / path.name)
    with (staging / 'single.rs').open('a') as out:
        out.write('\n#[path = "reply_consent.rs"]\nmod reply_consent;\n')
    root = (source.parent / 'article_session.rs').read_text()
    (staging / 'lib.rs').write_text(root.replace('article_session/model.rs', 'model.rs'))
    output = target / 'reader/release'
    command = ['rustc', '+1.96.0', '--edition=2024', '--test', '-D', 'warnings', '-O',
               str(staging / 'lib.rs'), '-L', 'dependency=' + str(output / 'deps')]
    for name in ('rustix', 'faction_terminal', 'faction_core', 'faction_articles'):
        command += ['--extern', name + '=' + str(output / ('lib' + name + '.rlib'))]
    binary = staging / 'reply-consent'
    subprocess.run(command + ['-o', str(binary)], cwd=repository, check=True, timeout=120)
    print(binary, flush=True)
    with tempfile.TemporaryDirectory(prefix='reply564-tests-', dir=target) as directory:
        result = subprocess.run([binary, 'single::reply_consent::', '--test-threads=1'],
                                env=dict(os.environ, TMPDIR=directory),
                                capture_output=True, text=True, timeout=90)
        print(result.stdout, end='')
        print(result.stderr, end='')
        expected = 'test result: ok. 7 passed; 0 failed; 0 ignored;'
        if result.returncode or expected not in result.stdout:
            raise RuntimeError('reply consent contract tests failed or absent')
        if any(Path(directory).iterdir()):
            raise RuntimeError('disposable board fixture remains')
    print('Reply fixtures removed; staged executed source retained')


if __name__ == '__main__':
    main()
