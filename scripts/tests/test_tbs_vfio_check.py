import importlib.util
import tempfile
import unittest
from pathlib import Path


spec = importlib.util.spec_from_file_location(
    "tbs_vfio_check", Path(__file__).resolve().parents[1] / "tbs-vfio-check.py"
)
vfio = importlib.util.module_from_spec(spec)
spec.loader.exec_module(vfio)


class VfioControllerTest(unittest.TestCase):
    address = "0000:03:00.0"

    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        root = Path(work.name)
        self.sysfs = root / "sys"
        self.dev = root / "dev"
        self.device = self.sysfs / "bus/pci/devices" / self.address
        self.device.mkdir(parents=True)
        (self.device / "class").write_text("0x0c0330\n")
        (self.device / "driver").symlink_to(self.sysfs / "bus/pci/drivers/vfio-pci")
        self.group = self.sysfs / "kernel/iommu_groups/12"
        (self.group / "devices").mkdir(parents=True)
        (self.group / "devices" / self.address).symlink_to(self.device)
        (self.device / "iommu_group").symlink_to(self.group)
        self.unsafe = self.sysfs / "module/vfio/parameters/enable_unsafe_noiommu_mode"
        self.unsafe.parent.mkdir(parents=True)
        self.unsafe.write_text("N\n")
        (self.dev / "vfio").mkdir(parents=True)
        for node in ("kvm", "vfio/vfio", "vfio/12"):
            (self.dev / node).symlink_to("/dev/null")

    def check_controller(self):
        vfio.check_controller(self.address, self.sysfs, self.dev)

    def test_isolated_controller(self):
        self.check_controller()

    def test_refuses_shared_group(self):
        (self.group / "devices/0000:03:00.1").touch()
        with self.assertRaisesRegex(ValueError, "ausschließlich"):
            self.check_controller()

    def test_refuses_host_driver(self):
        (self.device / "driver").unlink()
        (self.device / "driver").symlink_to(self.sysfs / "bus/pci/drivers/xhci_hcd")
        with self.assertRaisesRegex(ValueError, "vfio-pci"):
            self.check_controller()

    def test_refuses_unsafe_vfio(self):
        self.unsafe.write_text("Y\n")
        with self.assertRaisesRegex(ValueError, "ohne IOMMU"):
            self.check_controller()

    def test_requires_device_node(self):
        (self.dev / "vfio/12").unlink()
        with self.assertRaisesRegex(ValueError, "vfio/12"):
            self.check_controller()
