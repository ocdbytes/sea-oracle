"""Model-free checks for the local MLX adapter's transport guards."""

import argparse
import importlib.util
import socket
import sys
import threading
import types
import unittest
from http.server import BaseHTTPRequestHandler
from pathlib import Path
from unittest.mock import patch


# Only class bases are needed here. The managed preflight separately checks
# the actual upstream request parser and model-selection hooks.
mlx = types.ModuleType("mlx_lm")
mlx.server = types.SimpleNamespace(APIHandler=BaseHTTPRequestHandler, ModelProvider=object)
spec = importlib.util.spec_from_file_location(
    "oracle_mlx_server", Path(__file__).resolve().parents[1] / "mlx_server.py"
)
adapter = importlib.util.module_from_spec(spec)
with patch.dict(sys.modules, {"mlx_lm": mlx}):
    spec.loader.exec_module(adapter)


class TransportTests(unittest.TestCase):
    def test_request_read_deadline_is_shared_by_headers_and_body(self):
        budget = adapter.REQUEST_READ_TIMEOUT
        ticks = iter([0, budget / 4, budget / 2])
        reached_body = []
        client, server = socket.socketpair()

        class Handler(adapter.LocalHandler):
            response_generator = argparse.Namespace(cli_args=argparse.Namespace(port=80))

            def do_POST(self):
                reached_body.append(True)
                client.sendall(b"{}")
                self.rfile.read(2)
                self.send_response(204)
                self.end_headers()

        clock = types.SimpleNamespace(monotonic=lambda: next(ticks, budget + 1))
        with client, server, patch.object(adapter, "time", clock):
            client.settimeout(1)
            client.sendall(
                b"POST /v1/chat/completions HTTP/1.0\r\nHost: localhost\r\n"
                b"Content-Type: application/json\r\nContent-Length: 2\r\n\r\n"
            )
            Handler(server, ("127.0.0.1", 1), None)
            server.shutdown(socket.SHUT_WR)
            self.assertEqual(reached_body, [True])
            self.assertEqual(client.recv(4096), b"")

    def test_saturation_closes_extra_connection_and_recovers_a_slot(self):
        entered = threading.Event()
        release = threading.Event()
        completed = threading.Event()

        def hold_slot(request, address, server):
            entered.set()
            if not release.wait(2):
                raise RuntimeError("handler did not receive the test release")
            request.sendall(b"served")

        class Server(adapter.LocalServer):
            def process_request_thread(self, *args):
                try:
                    super().process_request_thread(*args)
                finally:
                    completed.set()

        address = ("127.0.0.1", 1)
        with patch.object(adapter, "MAX_ACTIVE_HANDLERS", 1), Server(
            ("127.0.0.1", 0), hold_slot, bind_and_activate=False
        ) as server:
            first, active = socket.socketpair()
            extra, rejected = socket.socketpair()
            later, resumed = socket.socketpair()
            with first, active, extra, rejected, later, resumed:
                for client in (first, extra, later):
                    client.settimeout(1)
                server.process_request(active, address)
                try:
                    self.assertTrue(entered.wait(1))
                    server.process_request(rejected, address)
                    self.assertEqual(extra.recv(1), b"")
                finally:
                    release.set()
                self.assertTrue(completed.wait(1))
                with first.makefile("rb") as response:
                    self.assertEqual(response.read(), b"served")

                completed.clear()
                server.process_request(resumed, address)
                self.assertTrue(completed.wait(1))
                with later.makefile("rb") as response:
                    self.assertEqual(response.read(), b"served")


if __name__ == "__main__":
    unittest.main()
