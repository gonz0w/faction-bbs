"""Build the #579 member adapter with an isolated copy of the offline receipt model."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess

from reader import require


def stage(root):
    require(root.resolve() == root and not root.stat().st_mode & 0o077
            and (root / 'OWNED').is_file() and (root / 'OWNED').read_bytes() == b'579\n',
            'private #579 target required')
    here = Path(__file__).resolve().parent
    tests = here.parents[1] / 'crates/faction-core/tests'
    source = tests / 'article_session'
    src = root / 'source'
    src.mkdir(mode=0o700)
    for path in source.glob('*.rs'):
        shutil.copyfile(path, src / path.name)
    for name in ('adapter.rs', 'tests.rs', 'invited.rs'):
        shutil.copyfile(here / name, src / name)
    # Expose only the test receipt wrapper through the model's private modules.
    for parent, child in [('model', 'independent'), ('independent', 'endpoint'),
                          ('endpoint', 'single'), ('single', 'invited')]:
        with (src / (parent + '.rs')).open('a') as out:
            if child == 'invited':
                out.write('\n#[path = "invited.rs"]\nmod invited;\n')
            out.write(f'\npub(crate) use {child}::Receipt;\n')
    root_text = (tests / 'article_session.rs').read_text()
    (src / 'lib.rs').write_text(root_text.replace('article_session/model.rs', 'model.rs') + '''
mod adapter;

#[test]
#[ignore = "requires the isolated member reader driver"]
fn serve() {
    adapter::run().unwrap();
}
''')
    return src


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--target', type=Path, required=True)
    args = parser.parse_args()
    os.umask(0o077)
    root = args.target.absolute()
    src = stage(root)
    output = root / 'rust/release'
    command = ['rustc', '+1.96.0', '--edition=2024', '--test', '--cfg', 'invited',
               '-D', 'warnings', '-O', str(src / 'lib.rs'), '-L', 'dependency=' + str(output / 'deps')]
    for name in ('faction_core', 'faction_articles'):
        command += ['--extern', name + '=' + str(output / ('lib' + name + '.rlib'))]
    subprocess.run(command + ['-o', root / 'adapter/member-news'], check=True, timeout=120)


if __name__ == '__main__':
    main()
