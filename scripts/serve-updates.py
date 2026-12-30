"""Silent static HTTP server for local NianBaoTong signed updater artifacts.
Safe to run headless under pythonw.exe (suppresses stderr logging that crashes when stderr is None).
"""
import argparse
import functools
import http.server
import os
import socketserver


class QuietHandler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, format, *args):  # noqa: A002
        pass


class ReusableTCPServer(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--bind", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8787)
    parser.add_argument("--directory", default="dist-update")
    args = parser.parse_args()

    os.makedirs(args.directory, exist_ok=True)
    handler = functools.partial(QuietHandler, directory=args.directory)
    with ReusableTCPServer((args.bind, args.port), handler) as httpd:
        httpd.serve_forever()


if __name__ == "__main__":
    main()
