import http.client
import http.server
import pathlib
import sys
import threading
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import satviewer_lan as lan


class Viewer(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        answer = f"{self.headers.get_all('X-SatViewer-Lan')} {body.decode()}".encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(answer)))
        self.end_headers()
        self.wfile.write(answer)

    def log_message(self, *_):
        pass


class LanTest(unittest.TestCase):
    def test_requests_are_marked(self):
        with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Viewer) as viewer:
            threading.Thread(target=viewer.serve_forever, daemon=True).start()
            server = lan.LanServer(0, viewer.server_port, "127.0.0.1")
            try:
                connection = http.client.HTTPConnection("127.0.0.1", server.port, timeout=5)
                connection.request("POST", "/login", body="x" * 50_000)
                answer = connection.getresponse().read()
                self.assertEqual(answer, b"['1'] " + b"x" * 50_000)
                connection.close()
            finally:
                server.close()
                viewer.shutdown()
            with self.assertRaises(OSError):
                http.client.HTTPConnection("127.0.0.1", server.port, timeout=2).request("GET", "/")

    def test_only_private_addresses(self):
        self.assertTrue(lan.at_home("192.168.1.20"))
        self.assertFalse(lan.at_home("93.184.216.34"))
        self.assertFalse(lan.at_home("x"))

    def test_search_of_a_tv(self):
        announcer = lan.Announcer.__new__(lan.Announcer)
        announcer.device, announcer.port = "1-2", 8231
        search = "M-SEARCH * HTTP/1.1\r\nMAN: \"ssdp:discover\"\r\nST: {}\r\n\r\n"
        one = announcer.answers(search.format(lan.TARGETS[1]).encode(), "192.168.1.5")
        self.assertEqual(len(one), 1)
        self.assertIn(b"LOCATION: http://192.168.1.5:8231/dlna/device.xml\r\n", one[0])
        self.assertEqual(len(announcer.answers(search.format("ssdp:all").encode(), "x")), 5)
        self.assertEqual(announcer.answers(search.format("other").encode(), "x"), [])
        self.assertEqual(announcer.answers(b"NOTIFY * HTTP/1.1\r\n\r\n", "x"), [])


if __name__ == "__main__":
    unittest.main()
