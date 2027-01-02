import os
import subprocess
import tempfile
import unittest
from pathlib import Path


VM_SCRIPT = Path(__file__).resolve().parents[1] / "tbs-test-vm.sh"
VIEWER_SCRIPT = VM_SCRIPT.with_name("sat-viewer.sh")
ABI = "tbs-2ce787de-paired-v4"


class VmModulePairTest(unittest.TestCase):
    def test_usb_test_rejects_mixed_controller_modes(self):
        result = subprocess.run(
            ["sh", str(VM_SCRIPT), "--usb-test", "--experimental-vfio=0000:79:00.3"],
            capture_output=True, text=True, timeout=5,
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn("schließen sich aus", result.stderr)

    def test_usb_preflight_selects_only_one_unbound_tuner(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            devices = root / "sys/bus/usb/devices"
            devices.mkdir(parents=True)
            # Use a private sysfs fixture and a harmless character device.
            script = VM_SCRIPT.read_text().replace("/sys/", f"{root}/sys/").replace(
                "/dev/bus/usb/", f"{root}/dev/bus/usb/"
            )
            path = root / "check.sh"
            path.write_text(script)
            modinfo = root / "modinfo"
            modinfo.write_text("#!/bin/sh\nexit 1\n")
            modinfo.chmod(0o755)

            def add_device(port, vendor, product, number):
                device = devices / port
                device.mkdir()
                for key, value in (("idVendor", vendor), ("idProduct", product),
                                   ("busnum", port.split("-")[0]), ("devnum", number)):
                    (device / key).write_text(value)
                node = root / "dev/bus/usb" / f"{int(port.split('-')[0]):03d}" / f"{int(number):03d}"
                node.parent.mkdir(parents=True, exist_ok=True)
                node.symlink_to("/dev/null")
                return node

            def check():
                return subprocess.run(
                    ["sh", str(path), "--check", "--usb-test"], capture_output=True,
                    text=True, timeout=5, env={**os.environ, "PATH": f"{root}:/usr/bin:/bin"},
                )

            add_device("1-2", "1532", "0099", "2")
            self.assertNotEqual(check().returncode, 0)
            node = add_device("7-1.3", "734c", "5580", "11")
            result = check()
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn(str(node), result.stdout)
            interface = devices / "7-1.3:1.0"
            interface.mkdir()
            (interface / "driver").symlink_to("/dev/null")
            self.assertIn("bereits belegt", check().stderr)
            (interface / "driver").unlink()
            add_device("2-4", "734c", "5580", "8")
            self.assertIn("Mehrere TBS5580", check().stderr)

    def test_default_hardware_commands_stop_before_vm_setup(self):
        for script, args in (
            (VM_SCRIPT, ("--setup", "--usb", "--kernel=/unused")),
            (VM_SCRIPT, ("--setup", "--usb", "--experimental-usb")),
            (VM_SCRIPT, ("--experimental-usb",)),
            (VIEWER_SCRIPT, ("--experimental-usb",)),
        ):
            with self.subTest(script=script.name):
                result = subprocess.run(
                    ["sh", str(script), *args], capture_output=True, text=True, timeout=5
                )
                self.assertEqual(result.returncode, 1)
                self.assertIn("Host-Stillstand ausgesetzt", result.stderr)
                self.assertNotIn("/unused", result.stderr)

    def test_driver_rejects_host_operations_before_build(self):
        driver = VM_SCRIPT.with_name("tbs-driver.sh")
        for args in ((), ("--load",), ("--full",), ("--tbs-installer",), ("--remove",)):
            with self.subTest(args=args):
                result = subprocess.run(
                    ["sh", str(driver), *args], capture_output=True, text=True, timeout=5
                )
                self.assertEqual(result.returncode, 1)
                self.assertIn("Host-Stillstand ausgesetzt", result.stderr)

    def test_menu_entry_is_valid_and_removable(self):
        with tempfile.TemporaryDirectory() as work:
            env = {**os.environ, "XDG_DATA_HOME": work}
            entry = Path(work) / "applications/sat-viewer.desktop"
            for option in ("--install", "--uninstall"):
                result = subprocess.run(
                    ["sh", str(VIEWER_SCRIPT), option], env=env,
                    capture_output=True, text=True, timeout=5,
                )
                self.assertEqual(result.returncode, 0, result.stderr)
                if option == "--install":
                    text = entry.read_text()
                    self.assertIn(f'Exec="{VIEWER_SCRIPT}" --desktop\n', text)
                    self.assertIn(f'Exec="{VIEWER_SCRIPT}" --stop\n', text)
            self.assertFalse(entry.exists())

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

    def test_refuses_previous_build_without_init_fixes(self):
        previous_abi = "tbs-2ce787de-paired-v2"
        result = self.check_modules(core_abi=previous_abi, driver_abi=previous_abi)
        self.assertEqual(result.returncode, 1)
        self.assertIn("nicht aus demselben geprüften Build", result.stderr)

    def test_accepts_modules_with_shared_layout_marker(self):
        result = self.check_modules(core_abi=ABI)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("Voraussetzungen erfüllt", result.stdout)
