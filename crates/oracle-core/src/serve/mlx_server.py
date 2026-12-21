"""Loopback-only, single-model adapter for compatible MLX-LM servers."""

import argparse
import ast
import hashlib
import inspect
import io
import json
import logging
import socket
import sys
import textwrap
import time
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from importlib import metadata
from pathlib import Path
from socketserver import TCPServer
from threading import BoundedSemaphore

from mlx_lm import server


REQUEST_READ_TIMEOUT = 10
RESPONSE_WRITE_TIMEOUT = 30
MAX_ACTIVE_HANDLERS = 8


# Reviewed security-sensitive hooks, not a distribution-version check. In
# particular, do_POST must invoke our validator before it constructs a request
# or starts inference. Ignore comments, docstrings and formatting; unrelated
# changes to inference or streaming do not invalidate these fingerprints.
REVIEWED = (
    ("APIHandler", "__init__", "29cd2a6d33d65386156249a6dae7398e32eba6a1c28745002702f007e8e3a076"),
    ("APIHandler", "do_POST", "5db6f354863a10a4bfb37ef1c11778c59cc1b3b07102f84ae29e72b2d6aeaa1c"),
    ("APIHandler", "handle_chat_completions", "6fb7ef2cb4dc9cc2a67795ad75399e4763617bcf704213ab5c6038b1a7b41e7f"),
    ("ModelProvider", "__init__", "e71d7ec22ca06a1164aa287f554126f0551d075fe7d4b4c6a33ab42e293b0222"),
    ("ModelProvider", "_load", "f5ed2454927621d8364b9a2bcdaef9e0e5a33a25f55e1c3f7ba719ac17db5f2d"),
    ("ModelProvider", "load", "84d807c860731fabf7ce52fc35d73c78658c7efed1cdc20584a64ea2d92d67c2"),
)


def check_adapter():
    for cls, method, expected in REVIEWED:
        hook = getattr(getattr(server, cls), method, None)
        try:
            (tree,) = ast.parse(textwrap.dedent(inspect.getsource(hook))).body
        except (OSError, TypeError, ValueError, SyntaxError):
            tree = None
        if isinstance(tree, ast.FunctionDef):
            for node in ast.walk(tree):
                if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                    if ast.get_docstring(node) is not None:
                        del node.body[0]
                    if hasattr(node, "type_params") and not node.type_params:
                        del node.type_params
            if hashlib.sha256(ast.dump(tree).encode()).hexdigest() == expected:
                continue
        raise RuntimeError(f"MLX-LM local adapter is incompatible with {cls}.{method}")


class SingleModelProvider(server.ModelProvider):
    def __init__(self, args, alias):
        self.alias = alias
        super().__init__(args)

    def load_default(self):
        self.load("default_model")

    def load(self, model_path, adapter_path=None, draft_model_path=None):
        if (
            model_path not in ("default_model", self.alias)
            or adapter_path is not None
            or draft_model_path not in (None, "default_model")
        ):
            raise ValueError("Only the configured model is available")
        return super().load("default_model", None, None)

    def _load(self, model_path, adapter_path=None, draft_model_path=None):
        if (
            model_path != self.cli_args.model
            or adapter_path is not None
            or draft_model_path is not None
            or not Path(model_path).is_dir()
        ):
            raise ValueError("Only the configured local model directory is available")
        return super()._load(model_path, None, None)


class DeadlineInput(io.RawIOBase):
    def __init__(self, raw, connection, deadline):
        super().__init__()
        self.raw = raw
        self.connection = connection
        self.deadline = deadline

    def readable(self):
        return True

    def readinto(self, buffer):
        # A socket inactivity timeout alone resets on every received chunk.
        # Limit each raw read to the time left in one header + body budget.
        remaining = self.deadline - time.monotonic()
        if remaining <= 0:
            raise TimeoutError("Request read deadline elapsed")
        self.connection.settimeout(remaining)
        try:
            count = self.raw.readinto(buffer)
            if time.monotonic() >= self.deadline:
                raise TimeoutError("Request read deadline elapsed")
            return count
        finally:
            # Bound stalled writes, not the lifetime of an active stream or
            # time spent waiting for the model to generate its next token.
            self.connection.settimeout(RESPONSE_WRITE_TIMEOUT)

    def close(self):
        try:
            self.raw.close()
        finally:
            super().close()


class RequestReader(io.BufferedReader):
    def readline(self, size=-1):
        line = super().readline(size)
        if not line.endswith(b"\n") and (size < 0 or len(line) < size):
            raise ConnectionError("Incomplete request line or headers")
        return line

    def read(self, size=-1):
        data = super().read(size)
        if size >= 0 and len(data) != size:
            raise ConnectionError("Incomplete request body")
        return data


class LocalHandler(server.APIHandler):
    protocol_version = "HTTP/1.0"
    handle = BaseHTTPRequestHandler.handle
    handle_one_request = BaseHTTPRequestHandler.handle_one_request
    rbufsize = 0  # Put the deadline below our buffer, not above a socket buffer.

    def setup(self):
        deadline = time.monotonic() + REQUEST_READ_TIMEOUT
        BaseHTTPRequestHandler.setup(self)
        self.connection.settimeout(RESPONSE_WRITE_TIMEOUT)
        self.rfile = RequestReader(DeadlineInput(self.rfile, self.connection, deadline))

    def parse_request(self):
        if not BaseHTTPRequestHandler.parse_request(self):
            return False

        args = self.response_generator.cli_args
        host = self.headers.get_all("Host", [])
        if "Origin" in self.headers or not (
            host in ([f"127.0.0.1:{args.port}"], [f"localhost:{args.port}"])
            or (args.port == 80 and host in (["127.0.0.1"], ["localhost"]))
        ):
            self.send_error(HTTPStatus.FORBIDDEN)
            return False

        # BaseHTTPRequestHandler normalizes leading double slashes in self.path.
        target = self.requestline.split()[1]
        if self.command == "GET" and target in ("/health", "/v1/models"):
            return True
        if self.command != "POST" or target != "/v1/chat/completions":
            self.send_error(HTTPStatus.NOT_FOUND)
            return False

        if "Transfer-Encoding" in self.headers:
            self.send_error(HTTPStatus.BAD_REQUEST)
            return False
        lengths = self.headers.get_all("Content-Length", [])
        if not lengths:
            self.send_error(HTTPStatus.LENGTH_REQUIRED)
            return False
        if (
            len(lengths) != 1
            or len(lengths[0]) > 7
            or not lengths[0].isascii()
            or not lengths[0].isdigit()
        ):
            self.send_error(HTTPStatus.BAD_REQUEST)
            return False
        if int(lengths[0]) == 0:
            self.send_error(HTTPStatus.BAD_REQUEST)
            return False
        if int(lengths[0]) > 8 * 1024 * 1024:
            self.send_error(HTTPStatus.REQUEST_ENTITY_TOO_LARGE)
            return False
        if (
            len(self.headers.get_all("Content-Type", [])) != 1
            or self.headers.get_content_type() != "application/json"
        ):
            self.send_error(HTTPStatus.UNSUPPORTED_MEDIA_TYPE)
            return False
        return True

    def do_GET(self):
        if self.path == "/health":
            healthy = self.response_generator.is_healthy
            status = HTTPStatus.OK if healthy else HTTPStatus.SERVICE_UNAVAILABLE
            payload = {"status": "ok" if healthy else "unavailable"}
        else:
            # parse_request allows only the two exact GET paths.
            status = HTTPStatus.OK
            payload = {
                "object": "list",
                "data": [
                    {
                        "id": self.response_generator.cli_args.alias,
                        "object": "model",
                        "created": self.created,
                    }
                ],
            }
        body = json.dumps(payload).encode()
        self._set_completion_headers(status)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _set_cors_headers(self):
        # Neither same-origin opt-ins nor permissive upstream defaults apply.
        pass

    def send_error(self, code, message=None, explain=None):
        # The standard parser can include raw request text in its errors.
        BaseHTTPRequestHandler.send_error(self, code)

    def log_request(self, code="-", size="-"):
        logging.info("MLX-LM HTTP %s", code)

    def validate_model_parameters(self):
        super().validate_model_parameters()
        alias = self.response_generator.cli_args.alias
        if self.requested_model not in ("default_model", alias):
            raise ValueError("Only the configured model is available")
        if self.adapter is not None or self.requested_draft_model not in (
            None,
            "default_model",
        ):
            raise ValueError("Adapters and draft models are not supported")

        # Upstream chat handling inlines image URLs after this validation hook.
        messages = self.body.get("messages")
        if not isinstance(messages, list):
            raise ValueError("messages must be an array of text messages")
        for message in messages:
            if not isinstance(message, dict) or not isinstance(message.get("role"), str):
                raise ValueError("Each message must have a role and text content")
            content = message.get("content")
            if isinstance(content, str):
                continue
            if (
                content is None
                and message["role"] == "assistant"
                and isinstance(message.get("tool_calls"), list)
                and message["tool_calls"]
            ):
                continue
            if isinstance(content, list) and all(
                isinstance(part, dict)
                and part.get("type") == "text"
                and isinstance(part.get("text"), str)
                for part in content
            ):
                continue
            raise ValueError("Only text message content is supported")
        self.requested_model = alias


class LocalServer(ThreadingHTTPServer):
    def __init__(self, *args, **kwargs):
        self.active_handlers = BoundedSemaphore(MAX_ACTIVE_HANDLERS)
        super().__init__(*args, **kwargs)

    def process_request(self, request, client_address):
        # Drop overload without starting or queuing another handler thread.
        if not self.active_handlers.acquire(blocking=False):
            self.shutdown_request(request)
            return
        try:
            super().process_request(request, client_address)
        except Exception:
            self.active_handlers.release()
            raise

    def process_request_thread(self, request, client_address):
        try:
            super().process_request_thread(request, client_address)
        finally:
            self.active_handlers.release()

    def server_bind(self):
        # HTTPServer.server_bind does a reverse DNS lookup; we know the origin.
        TCPServer.server_bind(self)
        self.server_name, self.server_port = self.server_address

    def handle_error(self, request, client_address):
        # Do not dump a request-handling traceback containing input.
        logging.error("MLX-LM could not process a local HTTP request")


def check_requests(fingerprint):
    # Exercise the real upstream parser and the adapter without opening a
    # listener or loading a model. Stop before the inference entry point.
    class ParserCheck(LocalHandler):
        def handle_completion(self, request, stop_words):
            if self.requested_model != "oracle-check" or request.messages[0]["content"] != "Hi":
                raise RuntimeError("MLX-LM local adapter changed the validated request")
            self.send_response(HTTPStatus.NO_CONTENT)
            self.end_headers()

    def check(port, host, request, status, *, truncated=False):
        args = make_args("/unused", "oracle-check", port, "512", "512", "")
        generator = argparse.Namespace(cli_args=args)
        body = json.dumps(request).encode()
        request_head = (
            "POST /v1/chat/completions HTTP/1.0\r\n"
            f"Host: {host}\r\n"
            "Content-Type: application/json\r\n"
            f"Content-Length: {len(body) + truncated}\r\n\r\n"
        ).encode()
        reader, writer = socket.socketpair()
        with writer:
            with reader:
                writer.sendall(request_head + body)
                writer.shutdown(socket.SHUT_WR)
                try:
                    ParserCheck(
                        generator, reader, ("127.0.0.1", 1), None, system_fingerprint=fingerprint
                    )
                except ConnectionError:
                    if not truncated:
                        raise
            with writer.makefile("rb") as response:
                if response.readline().split()[1:2] != ([status] if status else []):
                    raise RuntimeError("MLX-LM local adapter request validation is incompatible")

    text = {"messages": [{"role": "user", "content": "Hi"}]}
    image = {"messages": [{"role": "user", "content": [{"type": "image_url"}]}]}
    for request, status in (
        (text, b"204"),
        (dict(text, model="other-model"), b"400"),
        (dict(text, adapters="not-local"), b"400"),
        (dict(text, draft_model="not-local"), b"400"),
        (image, b"400"),
    ):
        check("8080", "127.0.0.1:8080", request, status)
    check("8080", "127.0.0.1", text, b"403")
    check("80", "localhost", text, b"204")
    check("80", "127.0.0.1:80", text, b"204")
    check("80", "localhost:81", text, b"403")
    check("80", "localhost", text, None, truncated=True)


class ServerLogFilter(logging.Filter):
    def filter(self, record):
        # Pinned upstream logs malformed JSON and non-object bodies verbatim
        # from do_POST, even with INFO logging. Keep body parsing upstream.
        return not (record.module == "server" and record.funcName == "do_POST")


def make_args(model, alias, port, max_tokens, prefill_step, kv_bits):
    return argparse.Namespace(
        model=model,
        alias=alias,
        adapter_path=None,
        host="127.0.0.1",
        port=int(port),
        allowed_origins=[],
        draft_model=None,
        num_draft_tokens=3,
        trust_remote_code=False,
        log_level="INFO",
        chat_template="",
        use_default_chat_template=False,
        temp=0.0,
        top_p=1.0,
        top_k=0,
        min_p=0.0,
        max_tokens=int(max_tokens),
        chat_template_args={},
        decode_concurrency=1,
        prompt_concurrency=1,
        prefill_step_size=int(prefill_step),
        prompt_cache_size=1,
        prompt_cache_bytes=None,
        kv_bits=int(kv_bits) if kv_bits else None,
        kv_group_size=64,
        quantized_kv_start=server.DEFAULT_QUANTIZED_KV_START,
        pipeline=False,
    )


def single_rank():
    group = server.mx.distributed.init()
    if group.size() != 1 or group.rank() != 0:
        raise RuntimeError("The local MLX server requires a single rank")


def check_runtime(version, mlx_version=None):
    if metadata.version("mlx-lm") != version:
        raise RuntimeError("Unexpected MLX-LM package version")
    if mlx_version is not None and metadata.version("mlx") != mlx_version:
        raise RuntimeError("Unexpected MLX package version")
    if not server.mx.metal.is_available():
        raise RuntimeError("MLX Metal is not available")
    single_rank()
    inspect.signature(server.ResponseGenerator).bind(None, None)
    inspect.signature(server.ResponseGenerator.stop_and_join).bind(None)
    check_requests(server.get_system_fingerprint())


def main():
    check_adapter()
    if sys.argv[1:2] == ["--check"]:
        check_runtime(*sys.argv[2:])
        return

    args = make_args(*sys.argv[1:])
    handler = logging.StreamHandler()
    handler.addFilter(ServerLogFilter())
    logging.basicConfig(
        level=args.log_level,
        handlers=[handler],
        format="%(asctime)s - %(levelname)s - %(message)s",
        force=True,
    )
    single_rank()
    server.maybe_set_recommended_wired_limit()
    provider = SingleModelProvider(args, args.alias)
    provider.load_default()
    generator = server.ResponseGenerator(provider, server.LRUPromptCache(args.prompt_cache_size))
    try:
        fingerprint = server.get_system_fingerprint()

        def local_handler(*request):
            return LocalHandler(generator, *request, system_fingerprint=fingerprint)

        # Own the listener and handler dispatch; upstream cannot substitute a
        # plain APIHandler or reinterpret the bind address.
        with LocalServer(("127.0.0.1", args.port), local_handler) as httpd:
            httpd.serve_forever()
    finally:
        # The generation thread is not a daemon; also stop it on bind failure.
        generator.stop_and_join()


if __name__ == "__main__":
    main()
