#!/usr/bin/env python3
"""Run QEMU with a bounded serial-console wait."""

import argparse
import http.client
import os
import selectors
import signal
import subprocess
import sys
import time


MARKER = b"SATVIEWER-VM: "
MAX_STAGE_WAIT = 30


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


def monitor(process, log, timeout, http_port):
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
            if (remaining is not None and remaining <= 0) or not selector.select(remaining):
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
                return process.wait(timeout=3)

            received_output = True
            log.write(chunk)
            sys.stdout.buffer.write(chunk)
            sys.stdout.buffer.flush()
            *lines, pending = (pending + chunk).split(b"\n")
            for line in lines:
                if not line.startswith(MARKER):
                    continue
                last_stage = line[len(MARKER):].rstrip(b"\r")
                stage_deadline = time.monotonic() + MAX_STAGE_WAIT
                if last_stage == b"viewer-ready" and http_port is not None:
                    try:
                        check_viewer(http_port)
                    except (OSError, RuntimeError, http.client.HTTPException) as error:
                        print(f"Weboberfläche über die VM-Weiterleitung nicht erreichbar: {error}", file=sys.stderr)
                        return 125
                    serving = True
                    print(f"SAT-Viewer läuft auf http://127.0.0.1:{http_port}/ (Beenden: Knopf in der Oberfläche oder Strg+C).", flush=True)


def run(command, log_path, timeout, http_port):
    process = None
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
                return monitor(process, log, timeout, http_port)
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
