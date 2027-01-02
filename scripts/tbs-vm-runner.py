#!/usr/bin/env python3
"""Run QEMU with a bounded serial-console wait.

While the viewer is running, this also restarts a hanging guest, keeps the PC
awake for recordings and wakes it for planned ones.
"""

import argparse
import http.client
import json
import os
import selectors
import signal
import subprocess
import sys
import threading
import time
import urllib.parse

from satviewer_lan import HomeAccess


MARKER = b"SATVIEWER-VM: "
MAX_STAGE_WAIT = 30
# The status also measures the signal and may take a while on a busy guest.
CHECK_SECONDS = float(os.environ.get("SATVIEWER_CHECK_SECONDS", "15"))
MAX_FAILED_CHECKS = 8
RESTART = 75
# A broken box must not be connected again and again.
MAX_RESTARTS = 3
RESTART_PERIOD = 3600
WAKE_BEFORE = 180
WAKE_ALARM = os.environ.get("SATVIEWER_WAKE_ALARM", "/sys/class/rtc/rtc0/wakealarm")


class Guard:
    """Watches the running viewer from the host."""

    def __init__(self, port):
        self.port = port
        self.failed = 0
        self.inhibitor = None
        self.alarm = None
        self.home = HomeAccess(port)
        self.done = threading.Event()
        self.thread = threading.Thread(target=self.watch, daemon=True)

    def start(self):
        self.thread.start()

    def watch(self):
        while not self.done.wait(CHECK_SECONDS):
            try:
                status = self.ask()
                self.failed = 0
            except (OSError, ValueError, http.client.HTTPException):
                self.failed += 1
                continue
            awake = status.get("awake") or {}
            self.open_home(status.get("lan") or {})
            self.keep_awake(bool(awake.get("needed")))
            self.set_alarm(awake.get("wake_unix"))

    def ask(self):
        connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=10)
        try:
            connection.request("GET", "/api/status")
            return json.loads(connection.getresponse().read())
        finally:
            connection.close()

    def open_home(self, wanted):
        """Opens or closes the way in from the home network as set by the user."""
        found = self.home.follow(wanted)
        # A restarted guest has forgotten the address.
        if found == (wanted.get("address") or "", wanted.get("problem") or ""):
            return
        query = urllib.parse.urlencode({"address": found[0], "problem": found[1]})
        connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=10)
        try:
            connection.request("POST", f"/api/lan/address?{query}")
            connection.getresponse().read()
        except (OSError, http.client.HTTPException):
            pass
        finally:
            connection.close()

    def hangs(self):
        return self.failed >= MAX_FAILED_CHECKS

    def keep_awake(self, needed):
        if needed and self.inhibitor is None:
            try:
                self.inhibitor = subprocess.Popen(
                    ["systemd-inhibit", "--what=sleep:idle", "--who=SAT-Viewer",
                     "--why=Aufnahme", "--mode=block", "sleep", "infinity"],
                    stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL, start_new_session=True,
                )
            except OSError:
                # Without systemd there is nothing to ask.
                self.inhibitor = False
        elif not needed and self.inhibitor:
            try:
                os.killpg(self.inhibitor.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            self.inhibitor.wait()
            self.inhibitor = None

    def set_alarm(self, start):
        alarm = max(int(start) - WAKE_BEFORE, 0) if start else None
        if alarm is not None and alarm <= time.time() + 60:
            return
        if alarm == self.alarm:
            return
        try:
            # The clock accepts a new time only after the old one is cleared.
            for value in ("0", str(alarm)) if alarm else ("0",):
                with open(WAKE_ALARM, "w") as file:
                    file.write(value)
        except OSError as error:
            print(f"Der PC lässt sich nicht für Aufnahmen aufwecken: {error}", file=sys.stderr)
        self.alarm = alarm

    def stop(self):
        # A planned alarm stays, so that the PC also wakes after a shutdown
        # of SAT-Viewer caused by sleep.
        self.done.set()
        self.thread.join(timeout=12)
        self.keep_awake(False)
        self.home.close()


def stop_vm(process):
    if process.poll() is not None:
        return
    try:
        os.killpg(process.pid, signal.SIGTERM)
        process.wait(timeout=3)
    except ProcessLookupError:
        pass
    except subprocess.TimeoutExpired:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        try:
            process.wait(timeout=2)
        except subprocess.TimeoutExpired:
            print(f"QEMU (PID {process.pid}) konnte vom Betriebssystem nicht beendet werden.", file=sys.stderr)


def check_viewer(port):
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=3)
    try:
        connection.request("GET", "/")
        response = connection.getresponse()
        if response.status != 200 or b"<title>SAT-Viewer</title>" not in response.read(65536):
            raise RuntimeError("Die SAT-Viewer-Oberfläche antwortet nicht wie erwartet.")
    finally:
        connection.close()


def monitor(process, log, timeout, http_port, guard):
    deadline = time.monotonic() + timeout
    stage_deadline = time.monotonic() + MAX_STAGE_WAIT
    last_stage = b""
    pending = b""
    received_output = False
    serving = False
    with selectors.DefaultSelector() as selector:
        selector.register(process.stdout, selectors.EVENT_READ)
        while True:
            remaining = None if serving else min(deadline, stage_deadline) - time.monotonic()
            if serving and not selector.select(5):
                if guard.hangs():
                    print("SAT-Viewer antwortet nicht mehr und startet neu.", file=sys.stderr)
                    return RESTART
                continue
            if not serving and (remaining <= 0 or not selector.select(remaining)):
                if not received_output:
                    print("QEMU hat vor dem Zeitlimit keine Ausgabe geliefert.", file=sys.stderr)
                elif not last_stage:
                    print("QEMU liefert Ausgabe, aber der Linux-Gast hat den Teststart nicht erreicht.", file=sys.stderr)
                else:
                    stage = last_stage.decode(errors="replace")
                    print(f"Zeitlimit im Gast erreicht. Letzter Testschritt: {stage}", file=sys.stderr)
                return 124

            chunk = os.read(process.stdout.fileno(), 65536)
            if not chunk:
                status = process.wait(timeout=3)
                # After a kernel panic QEMU ends without an error.
                if serving and last_stage not in (b"passed", b"update-requested"):
                    print("Die virtuelle Maschine ist abgestürzt und startet neu.", file=sys.stderr)
                    return RESTART
                return status

            received_output = True
            log.write(chunk)
            sys.stdout.buffer.write(chunk)
            sys.stdout.buffer.flush()
            *lines, pending = (pending + chunk).split(b"\n")
            for line in lines:
                if not line.startswith(MARKER):
                    continue
                last_stage = line[len(MARKER):].rstrip(b"\r")
                if last_stage == b"restart-requested":
                    print("Die Box liefert nichts mehr. SAT-Viewer startet neu.", file=sys.stderr)
                    process.wait(timeout=30)
                    return RESTART
                stage_deadline = time.monotonic() + MAX_STAGE_WAIT
                if last_stage == b"viewer-ready" and http_port is not None:
                    try:
                        check_viewer(http_port)
                    except (OSError, RuntimeError, http.client.HTTPException) as error:
                        print(f"Weboberfläche über die VM-Weiterleitung nicht erreichbar: {error}", file=sys.stderr)
                        return 125
                    serving = True
                    guard.start()
                    print(f"SAT-Viewer läuft auf http://127.0.0.1:{http_port}/ (Beenden: Knopf in der Oberfläche oder Strg+C).", flush=True)


def run(command, log_path, timeout, http_port):
    restarts = []
    while True:
        started = time.monotonic()
        status = run_once(command, log_path, timeout, http_port)
        if status != RESTART:
            return status
        restarts = [moment for moment in restarts if started - moment < RESTART_PERIOD]
        if len(restarts) >= MAX_RESTARTS:
            print("SAT-Viewer ist mehrmals abgestürzt. Prüfe die Box und starte neu.", file=sys.stderr)
            return 1
        restarts.append(started)
        os.replace(log_path, f"{log_path}.{len(restarts)}")
        # The box needs a moment after it was released.
        time.sleep(3)


def run_once(command, log_path, timeout, http_port):
    process = None
    guard = Guard(http_port)
    try:
        with open(log_path, "wb", buffering=0) as log:
            process = subprocess.Popen(
                command,
                stdin=subprocess.PIPE if http_port is not None else subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                start_new_session=True,
            )
            try:
                return monitor(process, log, timeout, http_port, guard)
            except KeyboardInterrupt:
                if http_port is None:
                    raise
                try:
                    output, _ = process.communicate(input=b"stop\n", timeout=10)
                except subprocess.TimeoutExpired:
                    print("Der Gast hat das Beenden nicht bestätigt.", file=sys.stderr)
                    return 130
                log.write(output)
                sys.stdout.buffer.write(output)
                sys.stdout.buffer.flush()
                return process.returncode
    except (OSError, subprocess.TimeoutExpired) as error:
        print(f"QEMU konnte den Test nicht abschließen: {error}", file=sys.stderr)
        return 125
    finally:
        if guard.thread.is_alive():
            guard.stop()
        if process is not None:
            stop_vm(process)
            process.stdout.close()
            if process.stdin is not None:
                process.stdin.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--http-port", type=int)
    parser.add_argument("log")
    parser.add_argument("timeout", type=int)
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    # Closing the terminal window also stops the guest properly.
    for number in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(number, signal.default_int_handler)
    try:
        status = run(args.command, args.log, args.timeout, args.http_port)
    except KeyboardInterrupt:
        return 130
    return status if status >= 0 else 128 - status


if __name__ == "__main__":
    sys.exit(main())
