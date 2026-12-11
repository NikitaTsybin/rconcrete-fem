"""Показать слои, исходные сущности и видимые размещения DWG."""

import argparse
from collections import Counter
from math import degrees
from pathlib import Path

import rconcretedwg as rdwg


def xyz(values):
    return "(" + ", ".join(f"{value:.6g}" for value in values) + ")"


def placement_key(item):
    # block_instance различает ячейки массива вставок с одним insert_path.
    return item["source_handle"], tuple(item["insert_path"]), item["block_instance"]


def inspect(path, layer_filter, limit):
    doc = rdwg.read(path)
    layers = doc.layers
    blocks = doc.blocks
    all_entities = doc.entities()
    sources = {item["handle"]: item for item in all_entities}

    def layer_name(handle):
        return layers.get(handle, {}).get("name") or f"#{handle:X}"

    def matches_layer(handle):
        return layer_filter is None or layer_name(handle) == layer_filter

    def insert_name(handle):
        insert = sources[handle]
        block = blocks[insert["block_handle"]]
        return f"{block['name'] or '<блок>'} (#{handle:X})"

    print(f"{path.name} · {doc.version} · объектов в DWG {doc.object_count}")
    print(f"INSUNITS={doc.insunits}, мм на единицу: {doc.millimeters_per_unit}")
    print(f"Слои: {len(layers)}, определения блоков: {len(blocks)}")
    print("\nИсходные сущности по типам, включая содержимое блоков и листов")
    for kind, count in sorted(Counter(item["kind"] for item in all_entities).items()):
        print(f"  {kind:12} {count}")
    if doc.skipped_object_types:
        print(f"Типов объектов вне прочитанного подмножества: {len(doc.skipped_object_types)}")
    if doc.skipped_features:
        print("Пропущенные возможности:", doc.skipped_features)

    # Одна исходная сущность в блоке может дать несколько разных размещений.
    modelspace = doc.modelspace()
    visible_counts = Counter(item["layer_handle"] for item in modelspace)
    print(f"\nВидимые примитивы в пространстве модели: {len(modelspace)}")
    for handle, layer in layers.items():
        if not matches_layer(handle):
            continue
        visibility = "видимый" if layer["visible"] else "скрытый"
        print(f"  #{handle:X} {layer_name(handle)} · {visibility} · {visible_counts[handle]} размещений")

    selected = [
        item for item in modelspace if matches_layer(item["layer_handle"])
    ]
    polylines = {
        placement_key(contour): contour for contour in doc.polyline_contours(layer=layer_filter)
    }
    # Сначала покажем элементы из блоков, чтобы было видно применение матрицы вставки.
    selected.sort(key=lambda item: not item["insert_path"])
    print(f"\nПервые {min(limit, len(selected))} из {len(selected)} выбранных размещений")
    for item in selected[:limit]:
        handle = item["source_handle"]
        source = sources[handle]
        kind = item["kind"]
        color = item["true_color"]
        color_label = f"RGB #{color:06X}" if color is not None else f"ACI {item['color_index']}"
        print(f"  {kind} #{handle:X} · {layer_name(item['layer_handle'])} · {color_label}")
        if item["insert_path"]:
            names = " → ".join(insert_name(i) for i in item["insert_path"])
            print(f"    Вставки: {names}")
        if kind == "LINE":
            print(f"    Мировые концы: {xyz(item['start'])} → {xyz(item['end'])}")
        elif kind in {"LWPOLYLINE", "POLYLINE"}:
            contour = polylines[placement_key(item)]
            closed = "замкнута" if contour["closed"] else "разомкнута"
            print(f"    {closed}, вершин {len(contour['vertices'])}")
            for i, world in enumerate(contour["vertices"][:4], 1):
                print(f"    {i}. XYZ {xyz(world)}")
            for i, segment in enumerate(contour["segments"], 1):
                if segment["kind"] != "LINE":
                    angle = degrees(segment["sweep"])
                    print(f"    {i}. {segment['kind']} · центр {xyz(segment['center'])} · угол {angle:.3f}°")
        elif kind in {"TEXT", "MTEXT"}:
            text = source["text"]
            print(f"    Текст DWG: {(text[:100] if text is not None else None)!r}")
        elif kind == "HATCH":
            print(f"    {source['name']} · граничных контуров {len(source['paths'])}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path, help="путь к DWG")
    parser.add_argument("--layer", help="показать размещения указанного слоя")
    parser.add_argument("--limit", type=int, default=6, help="сколько размещений показать")
    args = parser.parse_args()
    if args.limit < 0:
        parser.error("--limit должен быть неотрицательным")
    try:
        inspect(args.path, args.layer, args.limit)
    except (OSError, ValueError) as error:
        parser.exit(1, f"{args.path}: {error}\n")


if __name__ == "__main__":
    main()
