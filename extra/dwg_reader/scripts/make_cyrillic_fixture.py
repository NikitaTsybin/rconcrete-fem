"""Controlled wire edit of a pinned public R2000 test drawing, not a converter.

Rename Tavolo 2 -> Стены_Ёж and bloko -> Блок1, using same byte lengths and CP1251.
Update file/record CRCs. Original is never changed. This derivative is an encoding
pipeline test, not a claim of a separately native-CAD-authored Cyrillic sample.
Layout: ODA 5.4.1 §§2, 3.2.5–6, 20.1, 23.1. No external DWG implementation.
"""
import pathlib
import struct
import sys


def crc16(data, seed):
    crc = seed
    for byte in data:
        crc ^= byte
        for _ in range(8):
            crc = (crc >> 1) ^ (0xA001 if crc & 1 else 0)
    return crc


class Bits:
    def __init__(self, data, start, end):
        self.data, self.pos, self.end = data, start, end

    def bits(self, count):
        if self.pos + count > self.end:
            raise ValueError("fixture reader out of bounds")
        value = 0
        for _ in range(count):
            value = (value << 1) | ((self.data[self.pos // 8] >> (7 - self.pos % 8)) & 1)
            self.pos += 1
        return value

    def raw(self, count):
        return bytes(self.bits(8) for _ in range(count))

    def bs(self):
        mode = self.bits(2)
        return [lambda: int.from_bytes(self.raw(2), "little"), lambda: self.bits(8), lambda: 0, lambda: 256][mode]()

    def bl(self):
        mode = self.bits(2)
        if mode == 3:
            raise ValueError("reserved BL")
        return [lambda: int.from_bytes(self.raw(4), "little"), lambda: self.bits(8), lambda: 0][mode]()

    def handle(self):
        prefix = self.bits(8)
        return self.raw(prefix & 15)


def modular(data, pos, signed):
    value = shift = 0
    for _ in range(10):
        byte = data[pos]
        pos += 1
        last = byte < 128
        value |= (byte & (63 if signed and last else 127)) << shift
        shift += 7
        if last:
            return (-value if signed and byte & 64 else value), pos
    raise ValueError("overlong MC")


def generate(source, destination):
    source, destination = pathlib.Path(source).resolve(), pathlib.Path(destination).resolve()
    if source == destination:
        raise ValueError("must use a separate derived fixture path")
    data = bytearray(source.read_bytes())
    if data[:6] != b"AC1015":
        raise ValueError("requires AC1015 input")
    count = struct.unpack_from("<I", data, 21)[0]
    section = next(struct.unpack_from("<BII", data, 25 + i * 9) for i in range(count) if data[25 + i * 9] == 2)
    pos, end = section[1], section[1] + section[2]
    locations = []
    while pos < end:
        length = struct.unpack_from(">H", data, pos)[0]
        if length == 2:
            break
        p, handle, address = pos + 2, 0, 0
        while p < pos + length:
            delta, p = modular(data, p, False)
            offset, p = modular(data, p, True)
            handle, address = handle + delta, address + offset
            locations.append(address)
        pos += length + 2
    renamed = 0
    for address in locations:
        first = struct.unpack_from("<H", data, address)[0]
        if first & 0x8000:
            second = struct.unpack_from("<H", data, address + 2)[0]
            size, body = (first & 0x7FFF) | (second << 15), address + 4
        else:
            size, body = first, address + 2
        r = Bits(data, body * 8, (body + size) * 8)
        kind = r.bs()
        if kind not in (0x31, 0x33):
            continue
        r.raw(4)
        r.handle()
        while True:
            size_eed = r.bs()
            if size_eed == 0:
                break
            r.handle()
            r.raw(size_eed)
        r.bl()
        length = r.bs()
        start = r.pos
        name = r.raw(length)
        replacement = {b"Tavolo 2\0": "Стены_Ёж\0".encode("cp1251"), b"bloko\0": "Блок1\0".encode("cp1251")}.get(name)
        if replacement is None:
            continue
        assert len(replacement) == length
        for i, byte in enumerate(replacement):
            for bit in range(8):
                index = start + i * 8 + bit
                mask = 1 << (7 - index % 8)
                data[index // 8] = (data[index // 8] & ~mask) | (((byte >> (7 - bit)) & 1) * mask)
        struct.pack_into("<H", data, body + size, crc16(data[address:body + size], 0xC0C1))
        renamed += 1
    if renamed != 2:
        raise ValueError(f"expected exactly two known names, got {renamed}")
    struct.pack_into("<H", data, 19, 29)
    header_end = 25 + count * 9
    xor = {3: 0xA598, 4: 0x8101, 5: 0x3CC4, 6: 0x8461}[count]
    struct.pack_into("<H", data, header_end, crc16(data[:header_end], 0) ^ xor)
    destination.write_bytes(data)
    print(f"created derived CP1251 fixture: {destination.name}, {len(data)} bytes")


if __name__ == "__main__":
    generate(sys.argv[1], sys.argv[2])
