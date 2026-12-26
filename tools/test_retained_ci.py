"""Raw runner coverage is mandatory before existing command and step checks."""
from pathlib import Path
import re
import unittest

WORKFLOW = Path(__file__).resolve().parents[1] / '.github/workflows/documentation.yml'


class RetentionTests(unittest.TestCase):
    def test_retained_commands(self):
        source = WORKFLOW.read_text()
        self.assertIn(' -- cargo test --workspace --locked --release', source)
        from check_retained_ci import original_commands
        plain = original_commands(source)
        self.assertNotIn('run_retained.py', plain)
        self.assertIn('          cargo test --workspace --locked --release\n', plain)
        self.assertIn('          python3 tools/smoke_modern_terminals.py ', plain)
        self.assertIn('90s env FACTION321_CAPTURE_DIR=', plain)
        self.assertIn('          python3 -m unittest discover -s tools ', plain)

    def test_missing_duplicate_changed_or_displaced_route_rejected(self):
        from check_retained_ci import original_commands
        source = WORKFLOW.read_text()
        prefix = re.search(r'python3 -B tools/temper/run_retained.py [\w.-]+ -- ', source)[0]
        for bad in (source.replace(prefix, '', 1), source.replace(prefix, prefix * 2, 1),
                    source.replace(prefix, prefix.replace(' -- ', 'x -- '), 1),
                    source.replace('cargo test --workspace', 'cargo test --no-run --workspace'),
                    source.replace(prefix, 'true || ' + prefix, 1), source + prefix + '\n',
                    source.replace('        run: |', '        shell: sh\n        run: |', 1)):
            with self.assertRaises(ValueError):
                original_commands(bad)
