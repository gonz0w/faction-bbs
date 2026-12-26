"""Require the reviewed adapter on each selected test before inspecting original steps."""
import hashlib
from pathlib import Path
import re

WORKFLOW = Path(__file__).resolve().parents[1] / '.github/workflows/documentation.yml'
ADAPTER = 'python3 -B tools/temper/run_retained.py '
COMMAND = re.compile(r'(?<= )(cargo test |python3 (?:-m unittest |tools/(?:smoke_|probe_|check_inn_articles\.py)))')
PREFIX = re.compile(re.escape(ADAPTER) + r'[a-z0-9_.-]+ -- ')
# SHA-256 over ordered, unmodified test lines, including environments and timeouts.
TEST_INPUTS = '760c162dc4e41f05df41dc1e803c3a6ad908dd9c4f5d77a825f5fc10ed0dbe0d'


def route(line):
    match = COMMAND.search(line)
    if not match or not line.startswith('          '):
        return line
    name = match[1].split()[0]
    if name == 'python3':
        name = Path(line[match.start():].split()[1]).stem if 'tools/' in match[1] else 'unittest'
    suite = name + '-' + hashlib.sha256(line.encode()).hexdigest()[:16]
    return line[:match.start()] + ADAPTER + suite + ' -- ' + line[match.start():]


def original_commands(source):
    """Only the exact reviewed prefix is removable. Keep all prior step guards."""
    if re.search(r'(?m)^\s*shell\s*:', source):
        raise ValueError('custom CI shells are not allowed')
    lines = []
    selected = hashlib.sha256()
    for line in source.splitlines(keepends=True):
        plain = PREFIX.sub('', line, count=1)
        if 'run_retained.py' in plain or route(plain) != line:
            raise ValueError('missing, extra or altered test runner')
        if line != plain:
            selected.update(plain.encode())
        lines.append(plain)
    if selected.hexdigest() != TEST_INPUTS:
        raise ValueError('review changed CI test commands before updating the input digest')
    return ''.join(lines)


def reviewed_workflow():
    return original_commands(WORKFLOW.read_text())


if __name__ == '__main__':
    reviewed_workflow()
