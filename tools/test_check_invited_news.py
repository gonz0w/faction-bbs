"""Offline regression tests for the disposable NNTP reader fixture."""
import unittest

import check_invited_news as news


ARTICLE = (b"Message-ID: <one@owner.invalid>\r\nNewsgroups: faction.invited\r\n"
           b"Path: owner.invalid!not-for-mail\r\n\r\n.one\r\n.\r\n..two\r\n")


class NewsTests(unittest.TestCase):
    def test_read_only_single_group_and_removal(self):
        peer = news.Reader(ARTICLE, "owner")
        self.assertTrue(peer.reply(b"ARTICLE 1\r\n").startswith(b"412 "))
        self.assertTrue(peer.reply(b"POST\r\n").startswith(b"440 "))
        for command in (b"LIST", b"IHAVE <one@owner.invalid>", b"ARTICLE <one@owner.invalid>"):
            self.assertNotIn(b"one@owner", peer.reply(command + b"\r\n"))
        self.assertEqual(peer.reply(b"GROUP faction.invited\r\n"),
                         b"211 1 1 1 faction.invited\r\n")
        for group in (b"private", b"faction.invited.other", b"faction.invited faction.private"):
            self.assertTrue(peer.reply(b"GROUP " + group + b"\r\n").startswith(b"411 "))
        peer.reply(b"GROUP faction.invited\r\n")
        self.assertTrue(peer.reply(b"ARTICLE 2\r\n").startswith(b"423 "))
        self.assertEqual(peer.reply(b"ARTICLE 1\r\n"),
                         b"220 1 <one@owner.invalid> article\r\n" +
                         ARTICLE.split(b"\r\n\r\n")[0] +
                         b"\r\n\r\n..one\r\n..\r\n...two\r\n.\r\n")
        peer.remove()
        for command in (b"ARTICLE 1", b"GROUP faction.invited", b"CAPABILITIES"):
            self.assertEqual(peer.reply(command + b"\r\n"), b"400 unavailable\r\n")

    def test_fail_closed_before_serving(self):
        for bad in (ARTICLE + b"x", ARTICLE.replace(b"\r\n", b"\n"),
                    ARTICLE.replace(b"invited", b"invited,private"),
                    ARTICLE.replace(b"Path:", b"Control: cancel\r\nPath:"),
                    ARTICLE.replace(b"Path:", b"Approved: local\r\nPath:"),
                    ARTICLE.replace(b"Path:", b"Message-ID: <other@test>\r\nPath:"),
                    ARTICLE.replace(b"owner.invalid!", b"subscriber.invalid!"),
                    ARTICLE.replace(b"one@", b"one\r\nx@"),
                    ARTICLE + b"a" * 24576 + b"\r\n"):
            with self.assertRaises(ValueError):
                news.Reader(bad, "owner")

    def test_framing_and_read_limits(self):
        for bad in (b"GROUP faction.invited\n", b"POST\r\nARTICLE 1\r\n",
                    b"ARTICLE 1\0\r\n", b"x" * 511 + b"\r\n"):
            with self.assertRaises(ValueError):
                news.Reader(ARTICLE, "owner").reply(bad)
        sink = news.BoundedArticle()
        sink.write(b"x" * 24576)
        with self.assertRaises(ValueError):
            sink.write(b"y")
        self.assertEqual(len(sink.getvalue()), 24576)

    def test_wont_accept_skipped_or_failed_rust_node(self):
        self.assertTrue(news.passed(0, b"test result: ok. 1 passed; 0 failed;"))
        self.assertFalse(news.passed(1, b"test result: ok. 1 passed; 0 failed;"))
        self.assertFalse(news.passed(0, b"test result: ok. 0 passed; 0 failed;"))

    def test_tls_failure_must_be_observed_at_both_ends(self):
        import ssl
        from unittest.mock import Mock
        client = Mock(side_effect=ssl.SSLCertVerificationError())
        server = Mock()
        server.result.return_value = None
        news.expect_tls_denial(client, server, ssl.SSLCertVerificationError)
        server.result.return_value = ("TLSv1.2", 12)
        with self.assertRaises(ValueError):
            news.expect_tls_denial(client, server, ssl.SSLCertVerificationError)
        with self.assertRaises(ValueError):
            news.expect_tls_denial(Mock(), server, ssl.SSLCertVerificationError)
        with self.assertRaises(TimeoutError):
            news.expect_tls_denial(Mock(side_effect=TimeoutError()), server,
                                   ssl.SSLCertVerificationError)
