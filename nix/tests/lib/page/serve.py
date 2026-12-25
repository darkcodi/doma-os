"""serve.py FOLDER LOG: serves the page on port 8000, and writes what it says to a file, one line of JSON each."""

import http.server
import pathlib
import sys

folder, log = map(pathlib.Path, sys.argv[1:])
log.touch()
files = {"/": ("index.html", "text/html"), "/worker.js": ("worker.js", "text/javascript")}


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        name, kind = files.get(self.path, ("", ""))
        self.send_response(200 if name else 404)
        self.send_header("Content-Type", kind or "text/plain")
        self.end_headers()
        if name:
            self.wfile.write((folder / name).read_bytes())

    def do_POST(self) -> None:
        said = self.rfile.read(int(self.headers["Content-Length"]))
        with log.open("ab") as lines:
            lines.write(said + b"\n")
        self.send_response(204)
        self.end_headers()


http.server.ThreadingHTTPServer(("127.0.0.1", 8000), Handler).serve_forever()
