"""Serve FEM Web with Revit and MCP exchange on the same loopback address."""
import argparse
from functools import partial
from http.server import SimpleHTTPRequestHandler
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'integrations' / 'revit_bridge'))
from server import Handler as RevitHandler, PREFIX, make_server
sys.path.insert(0, str(ROOT / 'integrations' / 'fem_mcp'))
import relay as fem_mcp


class Handler(RevitHandler, SimpleHTTPRequestHandler):
    def is_revit_request(self):
        path = getattr(self, 'path', '').partition('?')[0]
        return path == PREFIX or path.startswith(PREFIX + '/')

    def do_GET(self):
        if self.path.startswith(fem_mcp.PREFIX + '/'):
            self._handle()
        elif self.is_revit_request():
            super().do_GET()
        else:
            SimpleHTTPRequestHandler.do_GET(self)

    def do_HEAD(self):
        if self.is_revit_request():
            self.send_error(405)
        else:
            SimpleHTTPRequestHandler.do_HEAD(self)

    def _handle(self):
        port = self.server.server_port
        allowed_hosts = {f'{name}:{port}' for name in ('127.0.0.1', 'localhost')}
        if port == 80:
            allowed_hosts.update(('127.0.0.1', 'localhost'))
        if self.headers.get('Host', '').lower() not in allowed_hosts:
            self.send_error(403)
            return
        if self.path.startswith(fem_mcp.PREFIX + '/'):
            return fem_mcp.handle(self)
        super()._handle()

    def log_message(self, format, *args):
        if not self.is_revit_request():
            SimpleHTTPRequestHandler.log_message(self, format, *args)

    def end_headers(self):
        self.send_header('Cross-Origin-Opener-Policy', 'same-origin')
        self.send_header('Cross-Origin-Embedder-Policy', 'require-corp')
        if self.command in ('GET', 'HEAD') and not self.is_revit_request():
            self.send_header('Cache-Control', 'no-cache')
        super().end_headers()


if __name__ == '__main__':
    parser = argparse.ArgumentParser()
    parser.add_argument('--port', type=int, default=8766)
    args = parser.parse_args()
    handler = partial(Handler, directory=str(ROOT / 'fem_web'))
    with make_server('127.0.0.1', args.port, handler=handler) as server:
        print(f'FEM Web listening on http://127.0.0.1:{server.server_port}/', flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass
