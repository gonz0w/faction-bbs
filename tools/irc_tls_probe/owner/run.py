"""Opt-in loopback only. Use the pinned #524 controller and two more local PTYs."""
import os
import subprocess
from types import SimpleNamespace
from pathlib import Path
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import check_verified_irc as irc
import irc_terminal as terminal
from smoke_endpoint_chat import SHARED, step, Screen


class LocalDriver(terminal.Driver):
    def __init__(self, stack, mode):
        super().__init__(stack, mode)
        self.local = {name: Screen(stack) for name in irc.NAMES}
        for name, screen in self.local.items():
            os.environ["LOCAL_" + name] = screen.path

    def before_release(self, phase, paths):
        self.paths = {path.name: path for path in paths}
        return super().before_release(phase, paths)

    def after_release(self, phase):
        print("released phase", phase, flush=True)
        if phase == 13:
            # No further shared keystrokes. The waiting subscriber must
            # progress locally and answer the idle check before withdrawal.
            root = self.paths["vaultbbs"]
            deadline = time.monotonic() + 4
            for marker in ("local-ready", "waiting"):
                path = root / marker
                while not path.is_file():
                    if time.monotonic() >= deadline:
                        raise RuntimeError("slow prompt did not progress: " + marker)
                    time.sleep(.005)
                path.unlink()
                if marker == "local-ready":
                    local = self.local["vaultbbs"]
                    local.send(b"local during retry\r")
                    local.wait([b"raven> local during retry"])
            (self.paths["blackbbs"] / "release-owner").touch(exist_ok=False)
        if phase == 14 and self.mode == "ansi":
            # Client::drop restores attributes and cursor visibility. Drain
            # both PTYs before waiting for their process groups to exit.
            for local in self.local.values():
                local.wait([b"\x1b[0m\x1b[?25h\r\n"])
        if phase not in (5, 12):
            return super().after_release(phase)
        for name, body in zip(irc.NAMES, (b'live owner', b'live subscriber')):
            step(self.screens[name], body + b'\n', SHARED, b'Queued')
        deadline = time.monotonic() + 3
        for name, local in self.local.items():
            marker = self.paths[name] / "local-ready"
            while not marker.is_file():
                if time.monotonic() >= deadline:
                    raise RuntimeError("no stalled native writer")
                time.sleep(.005)
            marker.unlink()
            local.send(b"local during retry\r")
        for local in self.local.values():
            local.wait([b"raven> local during retry"])
        for name, expected in zip(irc.NAMES, (b'raven@vault: live subscriber', b'raven@blackout: live owner')):
            step(self.screens[name], b'/poll\n', SHARED, expected)
        self.rounds += 1

    def audit(self):
        super().audit()
        for name in irc.NAMES:
            assert b"local during retry" not in self.screens[name].seen
            assert b"raven@" not in self.local[name].seen
            assert self.local[name].seen.count(b"raven> local during retry") == (3 if name == "vaultbbs" else 2)


if __name__ == "__main__":
    terminal.Driver = LocalDriver
    # The controller constructs a minimal child environment. Extend only the
    # two test processes, never the daemon or certificate generator.
    def launch(*args, **kwargs):
        env = kwargs.get("env") or {}
        if "FACTION_IRC_SIDE" in env:
            # Apply only to this child after exec, with no extra process.
            command, = args
            args = (["/bin/sh", "-c", 'ulimit -n 64 && exec "$@"', "board", *command],)
            env["LOCAL_PTY"] = os.environ["LOCAL_" + env["FACTION_IRC_SIDE"]]
            env["IRC_TLS_FIXTURES"] = str(Path(kwargs["cwd"]).parent)
        return subprocess.Popen(*args, **kwargs)

    terminal.sp = SimpleNamespace(Popen=launch, DEVNULL=subprocess.DEVNULL,
                                  PIPE=subprocess.PIPE, STDOUT=subprocess.STDOUT)
    irc.main()
