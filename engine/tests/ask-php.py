#!/usr/bin/env python3
"""Runs one PHP file through the socket of a PHP-FPM, as nginx would, and prints what it says.

  ask-php.py <socket> <file.php>

Exit code 3 when the worker ended without an answer: nginx says "502 Bad Gateway" then.
"""
import socket
import struct
import sys


def record(kind, body):
    return struct.pack(">BBHHBB", 1, kind, 1, len(body), 0, 0) + body


def read(link, size):
    got = b""
    while len(got) < size:
        part = link.recv(size - len(got))
        if not part:
            print("the worker ended without an answer")
            sys.exit(3)
        got += part
    return got


link = socket.socket(socket.AF_UNIX)
link.settimeout(15)
link.connect(sys.argv[1])
values = {"SCRIPT_FILENAME": sys.argv[2], "SCRIPT_NAME": "/test.php", "REQUEST_METHOD": "GET", "SERVER_PROTOCOL": "HTTP/1.1"}
params = b"".join(struct.pack(">II", len(k) | 1 << 31, len(v.encode()) | 1 << 31) + k.encode() + v.encode() for k, v in values.items())
link.sendall(record(1, struct.pack(">HB5x", 1, 0)) + record(4, params) + record(4, b"") + record(5, b""))
said = b""
while True:
    _, kind, _, size, padding, _ = struct.unpack(">BBHHBB", read(link, 8))
    body = read(link, size + padding)[:size]
    if kind == 6:
        said += body
    if kind == 3:
        print(said.decode(errors="replace").split("\r\n\r\n", 1)[-1])
        sys.exit(0)
