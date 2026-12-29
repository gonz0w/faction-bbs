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

    def test_bound_reader_requires_its_own_live_target(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            marker = root / 'OWNED'
            for issue in (601, 603):
                marker.write_text(f'{issue}\n')
                with self.assertRaises(AssertionError):
                    stage(root, live=True, bound_reader=True)
            marker.write_text('605\n')
            with self.assertRaises(AssertionError):
                stage(root, bound_reader=True)
            src = stage(root, live=True, bound_reader=True)
            for name in ('binding', 'followup', 'reader_tls'):
                self.assertTrue((src / f'{name}.rs').is_file())

    def test_local_acceptance_requires_its_own_target(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            marker = root / 'OWNED'
            marker.write_text('605\n')
            with self.assertRaises(AssertionError):
                stage(root, live=True, local_followup=True)
            marker.write_text('607\n')
            for flags in ({}, dict(live=True, bound_reader=True), dict(live=True, followup=True)):
                with self.assertRaises(AssertionError):
                    stage(root, local_followup=True, **flags)
            src = stage(root, live=True, local_followup=True)
            for name in ('binding', 'followup', 'reader_tls', 'local_followup'):
                self.assertTrue((src / f'{name}.rs').is_file())

    def test_reply_consent_cannot_enable_itself_on_local_only_target(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            marker = root / 'OWNED'
            marker.write_text('607\n')
            with self.assertRaises(AssertionError):
                stage(root, live=True, reply_consent=True)
            marker.write_text('609\n')
            for flags in ({}, dict(live=True, local_followup=True), dict(live=True, bound_reader=True)):
                with self.assertRaises(AssertionError):
                    stage(root, reply_consent=True, **flags)
            src = stage(root, live=True, reply_consent=True)
            self.assertTrue((src / 'reply_consent.rs').is_file())
            self.assertIn('mod reply_consent;', (src / 'invited.rs').read_text())

    def test_deliver_reply_cannot_enable_itself_on_consent_only_target(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            marker = root / 'OWNED'
            marker.write_text('609\n')
            with self.assertRaises(AssertionError):
                stage(root, live=True, deliver_reply=True)
            marker.write_text('611\n')
            for flags in ({}, dict(live=True, reply_consent=True), dict(live=True, bound_reader=True)):
                with self.assertRaises(AssertionError):
                    stage(root, deliver_reply=True, **flags)
            src = stage(root, live=True, deliver_reply=True)
            self.assertTrue((src / 'reply_delivery.rs').is_file())
            self.assertIn('mod reply_delivery;', (src / 'invited.rs').read_text())
