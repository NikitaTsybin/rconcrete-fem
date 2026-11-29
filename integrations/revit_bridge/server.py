"""In-memory relay for Revit/Dynamo and FEM Web. Run behind an HTTPS proxy."""

import argparse
from dataclasses import dataclass
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import hmac
import hashlib
import json
import secrets
from threading import BoundedSemaphore, Lock
import time
from urllib.parse import urlsplit


PREFIX = "/api/revit-bridge"


class RequestError(Exception):
    def __init__(self, status, message):
        self.status = status
        super().__init__(message)


@dataclass
class Session:
    token: str
    touched_at: float
    revision: int = 0
    model: dict | None = None
    pending: dict | None = None
    last_change_id: str | None = None
    operation_id: str | None = None
    operation_digest: str | None = None
    operation_change_id: str | None = None


class Relay:
    def __init__(self, max_sessions, idle_seconds):
        self.sessions = {}
        self.max_sessions = max_sessions
        self.idle_seconds = idle_seconds
        self.lock = Lock()

    def execute(self, method, path, authorization, body):
        with self.lock:
            now = time.monotonic()
            expired = [
                code for code, session in self.sessions.items()
                if now - session.touched_at >= self.idle_seconds
            ]
            for code in expired:
                del self.sessions[code]
            if path == ["sessions"] and method == "POST":
                if len(self.sessions) >= self.max_sessions:
                    raise RequestError(503, "Session limit reached")
                code = secrets.token_urlsafe(12)
                while code in self.sessions:
                    code = secrets.token_urlsafe(12)
                token = secrets.token_urlsafe(32)
                self.sessions[code] = Session(token, now)
                return 201, {"code": code, "token": token}

            if len(path) < 2 or path[0] != "sessions":
                raise RequestError(404, "Unknown endpoint")
            code, *resource = path[1:]
            session = self.sessions.get(code)
            if session is None:
                raise RequestError(404, "Session not found")

            if method == "GET" and resource == ["live-model"]:
                status, result = self._shared("GET", session, None)
                result = {**result, "pending": session.pending is not None}
            elif (method, resource) in (("GET", ["model"]), ("POST", ["changes"])):
                status, result = self._shared(method, session, body)
            else:
                self._authorize(session, authorization)
                status, result = self._owned(method, resource, session, body, code)
            session.touched_at = now
            return status, result

    @staticmethod
    def _authorize(session, authorization):
        expected = ("Bearer " + session.token).encode()
        if not hmac.compare_digest(authorization.encode(), expected):
            raise RequestError(401, "Valid bearer token required")

    @staticmethod
    def _model_at_revision(session, body):
        if not isinstance(body, dict):
            raise RequestError(400, "Expected a JSON object")
        revision = body.get("revision")
        model = body.get("model")
        if type(revision) is not int or revision < 0 or not isinstance(model, dict):
            raise RequestError(400, "Expected a nonnegative integer revision and a model object")
        if revision != session.revision:
            raise RequestError(409, "Stale revision")
        return model

    def _shared(self, method, session, body):
        if method == "GET":
            if session.model is None:
                raise RequestError(404, "Model not published")
            return 200, {"revision": session.revision, "model": session.model}
        operation = body.get("operation_id") if isinstance(body, dict) else None
        if operation is not None and (not isinstance(operation, str) or not 1 <= len(operation) <= 128):
            raise RequestError(400, "Invalid operation id")
        if operation is not None and operation == session.operation_id:
            fingerprint = hashlib.sha256(json.dumps(body.get("model"), sort_keys=True).encode()).hexdigest()
            if fingerprint != session.operation_digest:
                raise RequestError(409, "Operation id was reused with different changes")
            return 202, {"change_id": session.operation_change_id}
        model = self._model_at_revision(session, body)
        if session.model is None:
            raise RequestError(409, "Publish a model before submitting changes")
        if session.model.get("project_id") and model.get("project_id") != session.model["project_id"]:
            raise RequestError(409, "Changes belong to another FEM project")
        if session.model.get("document_id") and model.get("document_id") != session.model["document_id"]:
            raise RequestError(409, "Changes belong to another Revit document")
        if session.pending is not None:
            raise RequestError(409, "A change is already pending")
        change_id = secrets.token_urlsafe(16)
        session.pending = {"revision": session.revision, "model": model, "change_id": change_id}
        if operation is not None:
            session.operation_id = operation
            session.operation_digest = hashlib.sha256(json.dumps(model, sort_keys=True).encode()).hexdigest()
            session.operation_change_id = change_id
        return 202, {"change_id": change_id}

    def _owned(self, method, resource, session, body, code):
        if method == "DELETE" and not resource:
            del self.sessions[code]
            return 204, None
        if method == "GET" and resource == ["changes"]:
            return (200, session.pending) if session.pending is not None else (204, None)
        if method == "DELETE" and len(resource) == 2 and resource[0] == "changes":
            if session.pending is None or session.pending["change_id"] != resource[1]:
                raise RequestError(404, "Pending change not found")
            session.pending = None
            return 204, None
        if method == "PUT" and resource == ["model"]:
            if (
                session.revision > 0
                and isinstance(body, dict)
                and type(body.get("revision")) is int
                and body["revision"] == session.revision - 1
                and body.get("model") == session.model
                and body.get("change_id") == session.last_change_id
            ):
                return 200, {"revision": session.revision}
            model = self._model_at_revision(session, body)
            if session.model and session.model.get("project_id") and model.get("project_id") != session.model["project_id"]:
                raise RequestError(409, "Session belongs to another FEM project")
            if session.pending is not None:
                if body.get("change_id") != session.pending["change_id"]:
                    raise RequestError(409, "Acknowledge or discard the pending change first")
            elif "change_id" in body:
                raise RequestError(409, "Pending change not found")
            session.model = model
            session.last_change_id = body.get("change_id")
            session.pending = None
            session.revision += 1
            return 200, {"revision": session.revision}
        raise RequestError(404, "Unknown endpoint")


def reject_nonfinite(token):
    raise ValueError(f"Unsupported JSON constant: {token}")


def finite_float(token):
    value = float(token)
    if abs(value) == float("inf"):
        raise ValueError("Number outside supported JSON range")
    return value


class Handler(BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        # Request paths contain bearer-equivalent share codes.
        pass

    def setup(self):
        self.request.settimeout(30)
        super().setup()

    def do_GET(self):
        self._handle()

    def do_POST(self):
        self._handle()

    def do_PUT(self):
        self._handle()

    def do_DELETE(self):
        self._handle()

    def send_error(self, code, message=None, explain=None):
        self._respond(code, {"error": self.responses.get(code, ("Request failed",))[0]})

    def _read_body(self, required):
        if self.headers.get("Transfer-Encoding"):
            raise RequestError(400, "Transfer-Encoding is unsupported")
        lengths = self.headers.get_all("Content-Length", [])
        try:
            if len(lengths) > 1:
                raise ValueError
            length = int(lengths[0]) if lengths else 0
        except ValueError as error:
            raise RequestError(400, "Invalid Content-Length") from error
        if length < 0:
            raise RequestError(400, "Invalid Content-Length")
        if length > self.server.max_bytes:
            raise RequestError(413, "Model payload too large")
        if length == 0 and not required:
            return None
        if self.headers.get_content_type() != "application/json":
            raise RequestError(415, "Expected application/json")
        try:
            data = self.rfile.read(length)
            if len(data) != length:
                raise ValueError("Truncated body")
            return json.loads(data.decode("utf-8"), parse_constant=reject_nonfinite,
                              parse_float=finite_float)
        except (ValueError, RecursionError) as error:
            raise RequestError(400, "Invalid JSON") from error
        except TimeoutError as error:
            raise RequestError(408, "Request body timed out") from error

    def _handle(self):
        try:
            origin = self.headers.get("Origin")
            if origin is not None:
                allowed_origins = {
                    scheme + "://" + self.headers.get("Host", "")
                    for scheme in ("https", "http")
                }
                if origin not in allowed_origins:
                    raise RequestError(403, "Cross-origin requests are unsupported")
            path = urlsplit(self.path).path
            if not path.startswith(PREFIX + "/"):
                raise RequestError(404, "Unknown endpoint")
            components = path[len(PREFIX) + 1:].split("/")
            if self.command in ("POST", "PUT"):
                body = self._read_body(components != ["sessions"])
            else:
                body = None
            status, result = self.server.relay.execute(
                self.command, components, self.headers.get("Authorization", ""), body
            )
        except RequestError as error:
            status, result = error.status, {"error": str(error)}
        except ValueError:
            status, result = 400, {"error": "Invalid request"}
        self._respond(status, result)

    def _respond(self, status, result):
        self.send_response(status)
        self.send_header("Cache-Control", "no-store")
        self.send_header("Referrer-Policy", "no-referrer")
        self.send_header("X-Content-Type-Options", "nosniff")
        if result is None:
            self.end_headers()
            return
        data = json.dumps(result, separators=(",", ":")).encode()
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


class RelayServer(ThreadingHTTPServer):
    def __init__(self, address, max_connections, handler):
        self.connection_slots = BoundedSemaphore(max_connections)
        super().__init__(address, handler)

    def process_request(self, request, client_address):
        if not self.connection_slots.acquire(blocking=False):
            self.shutdown_request(request)
            return
        try:
            super().process_request(request, client_address)
        except BaseException:
            self.connection_slots.release()
            raise

    def process_request_thread(self, request, client_address):
        try:
            super().process_request_thread(request, client_address)
        finally:
            self.connection_slots.release()


def make_server(host, port, *, max_bytes=8 * 1024 * 1024, max_sessions=16,
                idle_seconds=28_800, handler=Handler):
    server = RelayServer((host, port), max_connections=8, handler=handler)
    server.max_bytes = max_bytes
    server.relay = Relay(max_sessions, idle_seconds)
    return server


def positive_integer(value):
    number = int(value)
    if number <= 0:
        raise argparse.ArgumentTypeError("must be positive")
    return number


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8765)
    parser.add_argument("--max-bytes", type=positive_integer, default=8 * 1024 * 1024)
    parser.add_argument("--max-sessions", type=positive_integer, default=16)
    parser.add_argument("--idle-seconds", type=positive_integer, default=28_800)
    options = parser.parse_args()
    with make_server(
        options.host, options.port, max_bytes=options.max_bytes,
        max_sessions=options.max_sessions, idle_seconds=options.idle_seconds,
    ) as server:
        print(f"Revit bridge listening on {server.server_address}", flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass


if __name__ == "__main__":
    main()
