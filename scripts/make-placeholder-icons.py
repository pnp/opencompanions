"""Generates OpenCompanion's original placeholder app icons.

The icons are a neutral slate rounded square with a white block letter
(C, F or P). They deliberately do not resemble any product icon and are used
whenever the local product icons in assets.local/ are absent.

Usage: python scripts/make-placeholder-icons.py
Writes res/placeholder/{calendar,files,people}.ico with PNG frames at the
sizes Windows uses: 16, 20, 24, 32, 40, 48, 64 and 256 pixels.
"""

import pathlib
import struct
import zlib

SIZES = (16, 20, 24, 32, 40, 48, 64, 256)
BACKGROUND = (0x4B, 0x55, 0x63)
FOREGROUND = (0xFF, 0xFF, 0xFF)
SAMPLES = 4

# Five-by-five block letters; "#" is a filled cell.
LETTERS = {
    "calendar": (".####", "#....", "#....", "#....", ".####"),
    "files": ("#####", "#....", "####.", "#....", "#...."),
    "people": ("####.", "#..#.", "####.", "#....", "#...."),
}


def inside_rounded_square(x, y, size):
    radius = size * 0.22
    nearest_x = min(max(x, radius), size - radius)
    nearest_y = min(max(y, radius), size - radius)
    return (x - nearest_x) ** 2 + (y - nearest_y) ** 2 <= radius * radius


def inside_letter(x, y, size, rows):
    margin = size * 0.25
    cell = (size - 2 * margin) / 5
    column = int((x - margin) // cell)
    row = int((y - margin) // cell)
    return 0 <= row < 5 and 0 <= column < 5 and rows[row][column] == "#"


def render(size, rows):
    pixels = bytearray()
    for py in range(size):
        pixels.append(0)  # PNG filter type: none
        for px in range(size):
            shape = letter = 0
            for sy in range(SAMPLES):
                for sx in range(SAMPLES):
                    x = px + (sx + 0.5) / SAMPLES
                    y = py + (sy + 0.5) / SAMPLES
                    if inside_rounded_square(x, y, size):
                        shape += 1
                        letter += inside_letter(x, y, size, rows)
            total = SAMPLES * SAMPLES
            if shape == 0:
                pixels += bytes(4)
                continue
            mix = letter / shape
            color = [round(b + (f - b) * mix) for b, f in zip(BACKGROUND, FOREGROUND)]
            pixels += bytes(color) + bytes([round(255 * shape / total)])
    return bytes(pixels)


def png(size, rows):
    def chunk(kind, data):
        return (
            struct.pack(">I", len(data))
            + kind
            + data
            + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
        )

    header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    image = zlib.compress(render(size, rows), 9)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", image)
        + chunk(b"IEND", b"")
    )


def icon(rows):
    frames = [png(size, rows) for size in SIZES]
    offset = 6 + 16 * len(frames)
    directory = struct.pack("<HHH", 0, 1, len(frames))
    for size, frame in zip(SIZES, frames):
        side = 0 if size == 256 else size
        directory += struct.pack("<BBBBHHII", side, side, 0, 0, 1, 32, len(frame), offset)
        offset += len(frame)
    return directory + b"".join(frames)


def main():
    output = pathlib.Path(__file__).resolve().parent.parent / "res" / "placeholder"
    output.mkdir(parents=True, exist_ok=True)
    for app, rows in LETTERS.items():
        path = output / f"{app}.ico"
        path.write_bytes(icon(rows))
        print(f"{path.name}: {path.stat().st_size} bytes")


if __name__ == "__main__":
    main()
