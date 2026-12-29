"""Dedicated offline build for the receipt reference experiment."""
from pathlib import Path
import tempfile
import unittest

from build_invited import stage


class BindingTests(unittest.TestCase):
    def test_binding_is_offline_and_separate_from_reader_trials(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            marker = root / 'OWNED'
            for issue in (579, 601):
                marker.write_text(f'{issue}\n')
                with self.assertRaises(AssertionError):
                    stage(root, binding=True)
            marker.write_text('603\n')
            with self.assertRaises(AssertionError):
                stage(root, live=True, binding=True)
            src = stage(root, binding=True)
            self.assertIn('mod binding;', (src / 'invited.rs').read_text())
            self.assertTrue((src / 'binding.rs').is_file())
            self.assertFalse((src / 'followup.rs').exists())
