"""Download pinned public test data only. No third-party source code is fetched.

Usage: python extra/dwg_reader/scripts/fetch_fixtures.py target/dwg-research/fixtures
The fixtures remain external to this crate and are not redistributed by it.
"""
import hashlib
import json
import pathlib
import sys
import urllib.request

manifest = pathlib.Path(__file__).resolve().parents[1] / "fixtures.lock.json"
output = pathlib.Path(sys.argv[1]).resolve()
output.mkdir(parents=True, exist_ok=True)
for item in json.loads(manifest.read_text(encoding="utf-8")):
    name = item["name"]
    if pathlib.Path(name).name != name:
        raise ValueError("fixture filename must not contain a directory")
    path = output / name
    data = path.read_bytes() if path.exists() else urllib.request.urlopen(item["url"], timeout=45).read()
    if len(data) != item["bytes"] or hashlib.sha256(data).hexdigest() != item["sha256"]:
        raise ValueError(f"fixture hash/size mismatch: {name}")
    if not path.exists():
        path.write_bytes(data)
    print(f"verified {name}: {len(data)} bytes")

from make_cyrillic_fixture import generate as generate_cyrillic
from make_text_escape_fixture import generate as generate_text_escape

# Controlled derivatives of the SHA-verified public source above;
# neither is a native-CAD-authored Cyrillic/escape drawing.
generate_cyrillic(output / "example_2000.dwg", output / "Cyrillic-2000.dwg")
generate_text_escape(output / "example_2000.dwg", output / "Text-escape-2000.dwg")
