"""Controlled equal-length edit of pinned public R2000 MTEXT0x179.

This is not a native-CAD-authored Cyrillic sample. Seven ASCII bytes "Teksto "
are replaced by a seven-byte CAD Unicode escape. Addresses and text length stay
unchanged; only the owning record CRC is recomputed. Cached text extents still
refer to the original content, so this only tests wire/text normalization.

Source: ODA5.4.1 sections2,20.4.46,23.1,28; own bit/CRC utilities.
"""
from pathlib import Path
import hashlib
import struct
import sys

from make_cyrillic_fixture import Bits, modular, crc16

SOURCE_SHA256 = "34574244d7556d1ef7b437443d9b3d1ad8662e1c669c42d80cff6a8a19799be9"
OUTPUT_SHA256 = "b0243656cdca8c56cc283078fd7d273029056fbb42c633abf334083daabaaaea"


def generate(source, destination):
    source = Path(source).resolve()
    destination = Path(destination).resolve()
    if source == destination:
        raise ValueError("Separate output is required")
    data = bytearray(source.read_bytes())
    if hashlib.sha256(data).hexdigest() != SOURCE_SHA256:
        raise ValueError("Pinned example_2000 source required")

    count = struct.unpack_from("<I", data, 21)[0]
    section = next(
        struct.unpack_from("<BII", data, 25 + i * 9)
        for i in range(count)
        if data[25 + i * 9] == 2
    )
    pos, end = section[1], section[1] + section[2]
    locations = []
    while pos < end:
        length = struct.unpack_from(">H", data, pos)[0]
        if length == 2:
            break
        cursor, handle, address = pos + 2, 0, 0
        while cursor < pos + length:
            delta, cursor = modular(data, cursor, False)
            offset, cursor = modular(data, cursor, True)
            handle += delta
            address += offset
            locations.append((handle, address))
        pos += length + 2

    changed = 0
    for handle, address in locations:
        if handle != 0x179:
            continue
        first = struct.unpack_from("<H", data, address)[0]
        if first & 0x8000:
            second = struct.unpack_from("<H", data, address + 2)[0]
            size, body = (first & 0x7FFF) | (second << 15), address + 4
        else:
            size, body = first, address + 2
        end = (body + size) * 8
        reader = Bits(data, body * 8, end)
        if reader.bs() != 0x2C:
            raise ValueError("Expected MTEXT")
        reader.raw(4)
        if int.from_bytes(reader.handle(), "big") != handle:
            raise ValueError("Handle mismatch")
        old, replacement = b"Teksto ", b"\\U+042F"
        candidates = [
            bit for bit in range(reader.pos, end - len(old) * 8 + 1)
            if Bits(data, bit, end).raw(len(old)) == old
        ]
        if len(candidates) != 1:
            raise ValueError("Expected exactly one text prefix")
        for index, byte in enumerate(replacement):
            for bit in range(8):
                at = candidates[0] + index * 8 + bit
                mask = 1 << (7 - at % 8)
                data[at // 8] = (data[at // 8] & ~mask) | (((byte >> (7 - bit)) & 1) * mask)
        struct.pack_into("<H", data, body + size, crc16(data[address:body + size], 0xC0C1))
        changed += 1
    if changed != 1:
        raise ValueError("MTEXT not changed")
    if hashlib.sha256(data).hexdigest() != OUTPUT_SHA256:
        raise ValueError("Derived fixture hash mismatch")
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_bytes(data)
    print(f"created controlled text-escape fixture: {destination.name}, {len(data)} bytes")


if __name__ == "__main__":
    generate(sys.argv[1], sys.argv[2])
