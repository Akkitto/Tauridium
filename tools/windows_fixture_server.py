"""Serve the account-free Windows GUI fixture on an exclusive loopback socket."""
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import socket
import sys


class FixtureServer(ThreadingHTTPServer):
  allow_reuse_address = False
  allow_reuse_port = False


def main() -> None:
  address = ("127.0.0.1", int(sys.argv[1]))
  with FixtureServer(address, SimpleHTTPRequestHandler, bind_and_activate=False) as server:
    server.socket.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
    server.server_bind()
    server.server_activate()
    print(server.server_port, flush=True)
    server.serve_forever()


if __name__ == "__main__":
  main()
