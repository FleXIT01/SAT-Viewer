import http.server
import signal
import subprocess
import sys
import tempfile
import textwrap
import threading
import time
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

    def test_viewer_survives_startup_deadline_and_receives_stop(self):
        class Viewer(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                self.send_response(200)
                self.end_headers()
                self.wfile.write(b"<title>SAT-Viewer</title>")

            def log_message(self, *_):
                pass

        with http.server.HTTPServer(("127.0.0.1", 0), Viewer) as server:
            worker = threading.Thread(target=server.serve_forever)
            worker.start()
            try:
                self.check_viewer_lifecycle(server.server_port)
            finally:
                server.shutdown()
                worker.join()

    def check_viewer_lifecycle(self, port):
        source = textwrap.dedent(r"""
            import sys
            print("SATVIEWER-VM: viewer-ready", flush=True)
            assert sys.stdin.readline() == "stop\n"
            print("SATVIEWER-VM: passed", flush=True)
        """)
        with tempfile.TemporaryDirectory() as work:
            log = Path(work) / "vm.log"
            with subprocess.Popen(
                [sys.executable, str(RUNNER), "--http-port", str(port),
                 str(log), "1", sys.executable, "-c", source],
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                text=True,
            ) as process:
                try:
                    time.sleep(2)
                    self.assertIsNone(process.poll())
                    process.send_signal(signal.SIGTERM)
                    output, error = process.communicate(timeout=10)
                    self.assertEqual(process.returncode, 0, error)
                    self.assertIn("SAT-Viewer läuft", output)
                    self.assertIn("SATVIEWER-VM: passed", log.read_text())
                finally:
                    if process.poll() is None:
                        process.terminate()
                        process.communicate(timeout=15)
