"""Lets other devices at home reach SAT-Viewer and announces it to TVs.

The guest itself is only reachable from this PC. Each passed on request gets a
header, by which SAT-Viewer asks for the code.
"""

import ipaddress
import selectors
import socket
import struct
import threading
import time

MARK = b"X-SatViewer-Lan: 1\r\n"
MAX_HEAD = 16384
MAX_CONNECTIONS = 48
SSDP = ("239.255.255.250", 1900)
TARGETS = (
    "upnp:rootdevice",
    "urn:schemas-upnp-org:device:MediaServer:1",
    "urn:schemas-upnp-org:service:ContentDirectory:1",
    "urn:schemas-upnp-org:service:ConnectionManager:1",
)
ANNOUNCE_SECONDS = 600


def own_address(peer="239.255.255.250"):
    """The address of this PC in the network of the peer. Sends nothing."""
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
        try:
            probe.connect((peer, 1900))
            return probe.getsockname()[0]
        except OSError:
            return None


def at_home(address):
    try:
        return ipaddress.ip_address(address).is_private
    except ValueError:
        return False


def read_head(connection):
    head = b""
    while b"\r\n\r\n" not in head and b"\n\n" not in head:
        part = connection.recv(4096)
        if not part or len(head) > MAX_HEAD:
            return None
        head += part
    return head


def marked(head):
    line, rest = head.split(b"\n", 1)
    return line + b"\n" + MARK + rest


class LanServer:
    """Passes connections from the home network on to SAT-Viewer."""

    def __init__(self, port, viewer_port, bind="0.0.0.0"):
        self.viewer_port = viewer_port
        self.slots = threading.BoundedSemaphore(MAX_CONNECTIONS)
        self.listener = socket.create_server((bind, port))
        self.port = self.listener.getsockname()[1]
        threading.Thread(target=self.accept, daemon=True).start()

    def accept(self):
        while True:
            try:
                connection, peer = self.listener.accept()
            except OSError:
                return
            if not at_home(peer[0]) or not self.slots.acquire(blocking=False):
                connection.close()
                continue
            threading.Thread(target=self.serve, args=(connection,), daemon=True).start()

    def serve(self, connection):
        try:
            with connection:
                connection.settimeout(10)
                head = read_head(connection)
                if head is None:
                    return
                with socket.create_connection(("127.0.0.1", self.viewer_port), timeout=10) as viewer:
                    viewer.sendall(marked(head))
                    self.relay(connection, viewer)
        except OSError:
            pass
        finally:
            self.slots.release()

    @staticmethod
    def relay(connection, viewer):
        # A paused player does not read for a long time.
        connection.settimeout(None)
        viewer.settimeout(None)
        for end in (connection, viewer):
            end.setsockopt(socket.SOL_SOCKET, socket.SO_KEEPALIVE, 1)
        with selectors.DefaultSelector() as selector:
            selector.register(connection, selectors.EVENT_READ, viewer)
            selector.register(viewer, selectors.EVENT_READ, connection)
            while True:
                for key, _ in selector.select():
                    data = key.fileobj.recv(65536)
                    if not data:
                        return
                    key.data.sendall(data)

    def close(self):
        # Wakes the waiting accept.
        try:
            self.listener.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
        self.listener.close()


class Announcer:
    """Answers TVs that search for media servers."""

    def __init__(self, device, port):
        self.device = device
        self.port = port
        self.done = threading.Event()
        self.socket = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.socket.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        if hasattr(socket, "SO_REUSEPORT"):
            self.socket.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEPORT, 1)
        self.socket.bind(("", SSDP[1]))
        group = struct.pack("4s4s", socket.inet_aton(SSDP[0]), socket.inet_aton("0.0.0.0"))
        self.socket.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP, group)
        self.socket.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_TTL, 2)
        self.socket.settimeout(1)
        self.thread = threading.Thread(target=self.run, daemon=True)
        self.thread.start()

    def names(self):
        own = f"uuid:{self.device}"
        return [(own, own)] + [(target, f"{own}::{target}") for target in TARGETS]

    def common(self, address):
        return (
            f"LOCATION: http://{address}:{self.port}/dlna/device.xml\r\n"
            "CACHE-CONTROL: max-age=1800\r\n"
            "SERVER: Linux UPnP/1.0 SAT-Viewer/1\r\n"
        )

    def answers(self, request, address):
        lines = request.decode("latin-1").split("\r\n")
        if not lines[0].startswith("M-SEARCH"):
            return []
        fields = dict(
            (name.strip().lower(), value.strip())
            for name, _, value in (line.partition(":") for line in lines[1:])
        )
        wanted = fields.get("st", "")
        return [
            f"HTTP/1.1 200 OK\r\n{self.common(address)}EXT:\r\nST: {target}\r\nUSN: {name}\r\n\r\n".encode()
            for target, name in self.names()
            if wanted in ("ssdp:all", target)
        ]

    def notify(self, kind):
        address = own_address()
        if address is None:
            return
        for target, name in self.names():
            text = (
                f"NOTIFY * HTTP/1.1\r\nHOST: {SSDP[0]}:{SSDP[1]}\r\n{self.common(address)}"
                f"NT: {target}\r\nNTS: ssdp:{kind}\r\nUSN: {name}\r\n\r\n"
            )
            try:
                self.socket.sendto(text.encode(), SSDP)
            except OSError:
                return

    def run(self):
        next_notice = 0
        while not self.done.is_set():
            if time.monotonic() >= next_notice:
                self.notify("alive")
                next_notice = time.monotonic() + ANNOUNCE_SECONDS
            try:
                request, peer = self.socket.recvfrom(4096)
            except OSError:
                continue
            address = own_address(peer[0])
            if address is None or not at_home(peer[0]):
                continue
            for answer in self.answers(request, address):
                try:
                    self.socket.sendto(answer, peer)
                except OSError:
                    break

    def close(self):
        self.done.set()
        self.thread.join(timeout=3)
        self.notify("byebye")
        self.socket.close()


class HomeAccess:
    """Follows the settings of SAT-Viewer."""

    def __init__(self, viewer_port):
        self.viewer_port = viewer_port
        self.server = None
        self.announcer = None
        self.problem = ""

    def follow(self, wanted):
        """Returns address and problem to show in SAT-Viewer."""
        self.problem = ""
        if wanted.get("enabled") and self.server is None:
            try:
                self.server = LanServer(self.viewer_port + 1, self.viewer_port)
            except OSError as error:
                self.problem = f"Port {self.viewer_port + 1} ist nicht frei: {error}"
        elif not wanted.get("enabled") and self.server:
            self.server.close()
            self.server = None
        tv = bool(self.server and wanted.get("dlna") and wanted.get("id"))
        if tv and self.announcer is None:
            try:
                self.announcer = Announcer(wanted["id"], self.server.port)
            except OSError as error:
                self.problem = f"Fernseher finden SAT-Viewer nicht: {error}"
        elif not tv and self.announcer:
            self.announcer.close()
            self.announcer = None
        address = own_address() if self.server else None
        if self.server and address is None:
            self.problem = "Dieser PC ist mit keinem Netzwerk verbunden."
        return f"{address}:{self.server.port}" if address else "", self.problem

    def close(self):
        self.follow({})
