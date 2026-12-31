#!/usr/bin/env python3
"""Check an already isolated xHCI controller without changing the host."""

import os
from pathlib import Path
import re
import sys


def check_controller(address, sysfs=Path("/sys"), dev=Path("/dev")):
    if not re.fullmatch(r"[0-9a-f]{4}:[0-9a-f]{2}:[0-9a-f]{2}\.[0-7]", address):
        raise ValueError("PCI-Adresse im Format 0000:03:00.0 angeben.")
    device = sysfs / "bus/pci/devices" / address
    if not device.is_dir() or (device / "class").read_text().strip() != "0x0c0330":
        raise ValueError("Die PCI-Adresse gehört zu keinem xHCI-USB-Controller.")
    driver = device / "driver"
    if not driver.is_symlink() or driver.resolve().name != "vfio-pci":
        raise ValueError("Der dedizierte USB-Controller muss bereits an vfio-pci gebunden sein.")
    group_link = device / "iommu_group"
    if not group_link.is_symlink():
        raise ValueError("Für den USB-Controller ist keine IOMMU-Gruppe verfügbar.")
    group = group_link.resolve(strict=True)
    if {member.name for member in (group / "devices").iterdir()} != {address}:
        raise ValueError("Die IOMMU-Gruppe muss ausschließlich diesen USB-Controller enthalten.")
    unsafe = sysfs / "module/vfio/parameters/enable_unsafe_noiommu_mode"
    if unsafe.exists() and unsafe.read_text().strip() != "N":
        raise ValueError("VFIO ohne IOMMU ist aktiviert. Deaktiviere diesen Modus vor dem Start.")
    for node in (dev / "kvm", dev / "vfio/vfio", dev / "vfio" / group.name):
        if not node.is_char_device() or not os.access(node, os.R_OK | os.W_OK):
            raise ValueError(f"Kein lesender und schreibender Zugriff auf {node}.")


if __name__ == "__main__":
    try:
        check_controller(sys.argv[1])
    except (OSError, ValueError) as error:
        sys.exit(f"VFIO-Vorprüfung fehlgeschlagen: {error}")
