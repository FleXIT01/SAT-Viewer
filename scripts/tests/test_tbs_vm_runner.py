import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path


RUNNER = Path(__file__).resolve().parents[1] / "tbs-vm-runner.py"


class VmRunnerTest(unittest.TestCase):
    def run_vm(self, source, timeout, usb=False):
        with tempfile.TemporaryDirectory() as work:
            log = Path(work) / "vm.log"
            command = [sys.executable, str(RUNNER)]
            if usb:
                command.append("--usb")
            run = subprocess.run(
                [*command, str(log), str(timeout), sys.executable, "-c", textwrap.dedent(source)],
                capture_output=True,
                text=True,
                timeout=10,
            )
            return run, log.read_text()

    def test_silent_process_times_out(self):
        result, log = self.run_vm("import time; time.sleep(20)", timeout=1)
        self.assertEqual(result.returncode, 124, result.stderr)
        self.assertIn("keine Ausgabe geliefert", result.stderr)
        self.assertEqual(log, "")

    def test_stalled_module_reports_last_step(self):
        result, log = self.run_vm(
            """
            import time
            print("SATVIEWER-VM: loading dvb_usb_tbs5580", flush=True)
            time.sleep(20)
            """,
            timeout=1,
        )
        self.assertEqual(result.returncode, 124, result.stderr)
        self.assertIn("Letzter Testschritt: loading dvb_usb_tbs5580", result.stderr)
        self.assertIn("SATVIEWER-VM: loading dvb_usb_tbs5580", log)

    def test_usb_hotplug_waits_for_guest_and_passes_device_ids(self):
        result, log = self.run_vm(
            r"""
            import json
            import os
            import select
            import socket
            import sys

            assert os.read(0, 1) == b""
            spec = sys.argv[sys.argv.index("-chardev") + 1]
            with socket.socket(fileno=int(spec.rsplit("=", 1)[1])) as channel:
                with channel.makefile("rb") as stream:
                    channel.sendall(b'{"QMP":{}}\n')
                    assert not select.select([channel], [], [], 0.1)[0]
                    print("SATVIEWER-VM: usb-ready", flush=True)
                    assert json.loads(stream.readline()) == {"execute": "qmp_capabilities"}
                    channel.sendall(b'{"return":{}}\n')
                    request = json.loads(stream.readline())
                    assert request["execute"] == "device_add"
                    assert request["arguments"]["bus"] == "sat-usb.0"
                    assert request["arguments"]["vendorid"] == 0x734C
                    assert request["arguments"]["productid"] == 0x5580
                    channel.sendall(b'{"return":{}}\n')
                    print("SATVIEWER-VM: passed", flush=True)
            """,
            timeout=5,
            usb=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr + log)
        self.assertIn("SATVIEWER-VM: passed", log)

    def test_usb_hotplug_error_is_reported(self):
        result, log = self.run_vm(
            r"""
            import socket
            import sys
            import time

            spec = sys.argv[sys.argv.index("-chardev") + 1]
            with socket.socket(fileno=int(spec.rsplit("=", 1)[1])) as channel:
                with channel.makefile("rb") as stream:
                    channel.sendall(b'{"QMP":{}}\n')
                    print("SATVIEWER-VM: usb-ready", flush=True)
                    stream.readline()
                    channel.sendall(b'{"return":{}}\n')
                    stream.readline()
                    channel.sendall(b'{"error":{"desc":"test USB passthrough failure"}}\n')
                    time.sleep(20)
            """,
            timeout=5,
            usb=True,
        )
        self.assertEqual(result.returncode, 125, result.stderr)
        self.assertIn("test USB passthrough failure", result.stderr)
        self.assertIn("SATVIEWER-VM: usb-ready", log)
