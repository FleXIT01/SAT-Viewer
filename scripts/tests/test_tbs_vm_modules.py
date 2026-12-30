import os
import subprocess
import tempfile
import unittest
from pathlib import Path


VM_SCRIPT = Path(__file__).resolve().parents[1] / "tbs-test-vm.sh"
VIEWER_SCRIPT = VM_SCRIPT.with_name("sat-viewer.sh")
ABI = "tbs-2ce787de-paired-v2"


class VmModulePairTest(unittest.TestCase):
    def test_default_hardware_commands_stop_before_vm_setup(self):
        for script, args in (
            (VM_SCRIPT, ("--setup", "--usb", "--kernel=/unused")),
            (VIEWER_SCRIPT, ()),
        ):
            with self.subTest(script=script.name):
                result = subprocess.run(
                    ["sh", str(script), *args], capture_output=True, text=True, timeout=5
                )
                self.assertEqual(result.returncode, 1)
                self.assertIn("Host-Stillstand ausgesetzt", result.stderr)
                self.assertNotIn("/unused", result.stderr)

    def test_host_status_does_not_start_viewer(self):
        result = subprocess.run(
            ["sh", str(VIEWER_SCRIPT), "--host-status"],
            capture_output=True, text=True, timeout=5,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("Host-Kernel:", result.stdout)
        self.assertNotIn("VM startet", result.stdout)

    def check_modules(self, core_abi, driver_abi=ABI):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            tools = root / "bin"
            tools.mkdir()
            kernel = root / "kernel"
            kernel.touch()
            release = "7.0.0-test"
            modules = root / "lib" / "modules" / release
            modules.mkdir(parents=True)
            (modules / "modules.dep.bin").touch()

            def stub(name, command):
                path = tools / name
                path.write_text("#!/bin/sh\n" + command)
                path.chmod(0o755)

            for name in ("qemu-system-x86_64", "kmod", "depmod", "cpio"):
                stub(name, "exit 99\n")
            stub("busybox", "printf '%s\n' sh mount dmesg ls sleep uname poweroff\n")
            stub(
                "modinfo",
                f'case "$*" in *"satviewer_dvb_usb_abi dvb_usb") printf "%s\\n" "{core_abi}" ;;\n'
                f'*"satviewer_dvb_usb_abi dvb_usb_tbs5580") printf "%s\\n" "{driver_abi}" ;;\n'
                "*) exit 99 ;; esac",
            )
            stub("modprobe", 'case "$*" in *--show-depends*) exit 0 ;; *) exit 99 ;; esac')
            return subprocess.run(
                ["sh", str(VM_SCRIPT), "--check", f"--release={release}",
                 f"--kernel={kernel}", f"--module-root={root}"],
                env={**os.environ, "PATH": f"{tools}:{os.environ['PATH']}"},
                capture_output=True,
                text=True,
                timeout=10,
            )

    def test_refuses_distribution_core_with_tbs_device_driver(self):
        result = self.check_modules(core_abi="")
        self.assertEqual(result.returncode, 1)
        self.assertIn("nicht aus demselben geprüften Build", result.stderr)

    def test_refuses_previous_build_without_transfer_fixes(self):
        previous_abi = "tbs-2ce787de-paired-v1"
        result = self.check_modules(core_abi=previous_abi, driver_abi=previous_abi)
        self.assertEqual(result.returncode, 1)
        self.assertIn("nicht aus demselben geprüften Build", result.stderr)

    def test_accepts_modules_with_shared_layout_marker(self):
        result = self.check_modules(core_abi=ABI)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("Voraussetzungen erfüllt", result.stdout)
