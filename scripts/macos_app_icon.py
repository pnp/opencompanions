"""Wrap the approved original PNG icon frames in a native ICNS container."""

import hashlib
import struct

PEOPLE_SHA256 = "a5f65e74575e589f23f60cc97de89d3db691bd64ac39bdaba1c02708592d7c20"
FILES_SHA256 = "cd7b67ca7d7ff0e9d5a744c840073431ee13c570adacf27a35b0a01804c7804d"
CALENDAR_SHA256 = "79f0425d27e10935775d09a6b8f480e1f2bc38553337c6aa59cf880b4aa71664"


def people_icon(source):
    return app_icon(source, PEOPLE_SHA256)


def files_icon(source):
    return app_icon(source, FILES_SHA256)


def calendar_icon(source):
    return app_icon(source, CALENDAR_SHA256)


def app_icon(source, expected):
    data = source.read_bytes()
    if hashlib.sha256(data).hexdigest() != expected:
        raise ValueError("App icon differs from its approved original.")
    reserved, kind, count = struct.unpack_from("<HHH", data)
    if reserved or kind != 1 or count != 8:
        raise ValueError("Unexpected app ICO directory.")
    frames = {}
    for index in range(count):
        width, height, _, _, _, _, size, offset = struct.unpack_from("<BBBBHHII", data, 6 + 16 * index)
        width, height = width or 256, height or 256
        image = data[offset:offset + size]
        if (len(image) != size or not image.startswith(b"\x89PNG\r\n\x1a\n")
                or image[12:16] != b"IHDR"
                or struct.unpack_from(">II", image, 16) != (width, height) or width != height):
            raise ValueError("Invalid source PNG frame.")
        frames[width] = image
    chunks = []
    for tag, size in ((b"icp4", 16), (b"icp5", 32), (b"icp6", 64),
                      (b"ic08", 256), (b"ic11", 32), (b"ic12", 64), (b"ic13", 256)):
        image = frames[size]
        chunks.append(tag + struct.pack(">I", len(image) + 8) + image)
    body = b"".join(chunks)
    return b"icns" + struct.pack(">I", len(body) + 8) + body
