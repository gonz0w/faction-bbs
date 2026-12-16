"""Offline checks for the shared-chat PTY oracle. Never launch any terminal."""
import unittest
import smoke_shared_chat as smoke


class TranscriptTests(unittest.TestCase):
    def test_inert_classic_and_isolated_markers(self):
        for mode in (False, True):
            smoke.audit(b"raven@vault: hello\r\n", mode, b"PRIVATE-B")
            for marker in (b"PRIVATE-B", b"DRAFT-B", b"FAILED-LINE", b"UNCONFIRMED",
                           b"faction-file:", b"\x1b]2;bad\x07"):
                with self.assertRaises(AssertionError) as result:
                    smoke.audit(marker, mode, b"PRIVATE-B")
                self.assertNotIn(marker.decode(), str(result.exception))
        with self.assertRaises(AssertionError):
            smoke.audit(b"\x1b[2Kplain", False, b"PRIVATE-B")
        smoke.audit(b"\r\x1b[2Kshared[#shared]> ", True, b"PRIVATE-B")
