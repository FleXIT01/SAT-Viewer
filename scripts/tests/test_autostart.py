import os
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "autostart.sh"


class AutostartTest(unittest.TestCase):
    def setUp(self):
        self.work = tempfile.TemporaryDirectory()
        self.addCleanup(self.work.cleanup)
        self.root = Path(self.work.name) / "root"
        (self.root / "etc/systemd/system").mkdir(parents=True)
        tools = Path(self.work.name) / "tools"
        tools.mkdir()
        self.calls = Path(self.work.name) / "calls"
        tool = tools / "systemctl"
        tool.write_text(f'#!/bin/sh\necho "$@" >> {self.calls}\n')
        tool.chmod(0o755)
        self.boot = Path(self.work.name) / "boot"
        self.boot.write_text("first\n")
        self.recordings = Path(self.work.name) / "Meine Videos"
        self.recordings.mkdir()
        self.environment = {
            **os.environ, "PATH": f"{tools}:{os.environ['PATH']}",
            "SATVIEWER_ROOT": str(self.root), "SATVIEWER_BOOT_ID": str(self.boot),
        }
        self.library = self.root / "usr/local/lib/satviewer"
        self.marker = self.root / "var/lib/satviewer-vm-usb-test/.autostart-running"

    def call(self, *arguments, script=SCRIPT):
        return subprocess.run(["sh", str(script), *map(str, arguments)], env=self.environment,
                              capture_output=True, text=True, timeout=10)

    def enable(self):
        result = self.call("enable", "/bin/true", self.recordings)
        self.assertEqual(result.returncode, 0, result.stderr)
        guest = self.library / "tbs-test-vm.sh"
        guest.write_text(f'#!/bin/sh\nprintf "%s\\n" "$@" > {self.calls}\nexit ${{GUEST:-0}}\n')

    def test_service_uses_its_own_copies_and_is_removed_again(self):
        self.enable()
        self.assertTrue((self.library / "satviewd").is_file())
        self.assertIn("enable satviewer.service", self.calls.read_text())
        result = self.call("run", script=self.library / "autostart.sh")
        self.assertEqual(result.returncode, 0, result.stderr)
        arguments = self.calls.read_text().splitlines()
        self.assertIn(f"--recordings-dir={self.recordings}", arguments)
        self.assertIn(f"--viewer={self.library}/satviewd", arguments)
        self.assertFalse(self.marker.exists())
        self.assertEqual(self.call("disable").returncode, 0)
        self.assertFalse(self.library.exists())
        self.assertEqual(list((self.root / "etc/systemd/system").iterdir()), [])

    def test_no_automatic_start_after_a_freeze(self):
        self.enable()
        self.marker.parent.mkdir(parents=True, exist_ok=True)
        self.marker.write_text("first\n")
        # The same start of the PC: the service only failed and may try again.
        self.assertEqual(self.call("run", script=self.library / "autostart.sh").returncode, 0)
        self.marker.write_text("first\n")
        self.boot.write_text("second\n")
        result = self.call("run", script=self.library / "autostart.sh")
        self.assertEqual(result.returncode, 77)
        self.assertEqual(self.call("start").returncode, 0)
        self.assertEqual(self.call("run", script=self.library / "autostart.sh").returncode, 0)


if __name__ == "__main__":
    unittest.main()
