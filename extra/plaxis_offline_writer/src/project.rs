use std::fmt::Write as _;
use std::io::Write as _;

use flate2::{read::GzDecoder, write::ZlibEncoder, Compression};
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, String>;
type Point = [f64; 3];
const EPOCH: &[u8] =
    b"\xef\xbb\xbf##~ running Plaxis3DInput.exe 2025.1.2.76\r\n## FEM binary project state\r\n";

#[derive(Clone, Deserialize)]
struct Node(String, u8, Value, BTreeMap<String, String>, Vec<Node>);

impl Node {
    fn name(&self) -> &str {
        &self.0
    }

    fn attr(&self, key: &str) -> Result<&str> {
        self.3
            .get(key)
            .map(String::as_str)
            .ok_or_else(|| format!("Missing PLAXIS attribute {key}"))
    }

    fn child(&self, name: &str) -> Result<&Node> {
        self.4
            .iter()
            .find(|item| item.name() == name)
            .ok_or_else(|| format!("Missing PLAXIS field {}/{}", self.name(), name))
    }

    fn child_mut(&mut self, name: &str) -> Result<&mut Node> {
        let parent = self.name().to_owned();
        self.4
            .iter_mut()
            .find(|item| item.name() == name)
            .ok_or_else(|| format!("Missing PLAXIS field {parent}/{name}"))
    }

    fn value(&mut self, name: &str, value: impl Into<Value>) -> Result<()> {
        self.child_mut(name)?.2 = value.into();
        Ok(())
    }

    fn label(&mut self, label: String) {
        self.3.insert("name".into(), label);
    }

    fn xyz(&mut self, point: Point, suffix: &str) -> Result<()> {
        for (axis, coordinate) in ["x", "y", "z"].into_iter().zip(point) {
            self.value(&format!("{axis}{suffix}"), coordinate)?;
        }
        Ok(())
    }

    fn replace_double(&mut self, key: &str, value: f64) -> usize {
        let mut count = usize::from(self.1 == 4 && self.name() == key);
        if count == 1 {
            self.2 = value.into();
        }
        for child in &mut self.4 {
            count += child.replace_double(key, value);
        }
        count
    }

    fn compress(&mut self, bytes: &[u8]) -> Result<()> {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        encoder.write_all(bytes).map_err(|e| e.to_string())?;
        let compressed = encoder.finish().map_err(|e| e.to_string())?;
        self.2 = compressed.into();
        self.3.insert(
            "node_uncompressed_size_bytes".into(),
            bytes.len().to_string(),
        );
        Ok(())
    }
}

#[derive(Default)]
struct GuidAllocator(u64);

impl GuidAllocator {
    fn collect(&mut self, node: &Node, replacements: &mut BTreeMap<String, String>) {
        if let Some(old) = node.3.get("id") {
            self.0 += 1;
            let mut mixed = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            mixed ^= mixed >> 31;
            replacements.insert(
                old.clone(),
                format!(
                    "{{{:08X}-{:04X}-4E01-BE00-{:012X}}}",
                    mixed >> 32,
                    mixed & 0xffff,
                    self.0
                ),
            );
        }
        for child in &node.4 {
            self.collect(child, replacements);
        }
    }

    fn duplicate(&mut self, node: &Node) -> Node {
        fn rewrite(node: &mut Node, ids: &BTreeMap<String, String>) {
            if let Some(id) = node.3.get_mut("id") {
                if let Some(new) = ids.get(id) {
                    *id = new.clone();
                }
            }
            if let Some(new) = node.2.as_str().and_then(|old| ids.get(old)) {
                node.2 = new.clone().into();
            }
            for child in &mut node.4 {
                rewrite(child, ids);
            }
        }
        let mut clone = node.clone();
        let mut replacements = BTreeMap::new();
        self.collect(node, &mut replacements);
        rewrite(&mut clone, &replacements);
        clone
    }
}

const SECTIONS: [&str; 9] = [
    "Elements",
    "Names",
    "DataDouble",
    "DataInt32",
    "DataInt64",
    "DataString",
    "DataBlob",
    "Attributes",
    "ElementsHierarchy",
];

#[derive(Default)]
struct State {
    buffers: [Vec<u8>; 9],
    names: BTreeMap<String, u64>,
    strings: BTreeMap<String, u64>,
}

fn push(buffer: &mut Vec<u8>, bytes: &[u8]) -> u64 {
    let offset = buffer.len() as u64;
    buffer.extend_from_slice(bytes);
    offset
}

fn atom(buffer: &mut Vec<u8>, bytes: &[u8]) -> u64 {
    let offset = push(buffer, &(bytes.len() as u64).to_le_bytes());
    push(buffer, bytes);
    offset
}

fn intern(buffer: &mut Vec<u8>, cache: &mut BTreeMap<String, u64>, value: &str) -> u64 {
    if let Some(offset) = cache.get(value) {
        return *offset;
    }
    let offset = atom(buffer, value.as_bytes());
    cache.insert(value.to_owned(), offset);
    offset
}

impl State {
    fn write(&mut self, node: &Node) -> Result<()> {
        let bad_value = || format!("Invalid state value for {}", node.name());
        let value = match node.1 {
            0 | 1 => node.2.as_u64().ok_or_else(bad_value)?,
            3 => push(
                &mut self.buffers[4],
                &node.2.as_i64().ok_or_else(bad_value)?.to_le_bytes(),
            ),
            4 => push(
                &mut self.buffers[2],
                &node.2.as_f64().ok_or_else(bad_value)?.to_le_bytes(),
            ),
            5 => intern(
                &mut self.buffers[5],
                &mut self.strings,
                node.2.as_str().ok_or_else(bad_value)?,
            ),
            6 => {
                let bytes = node
                    .2
                    .as_array()
                    .ok_or_else(bad_value)?
                    .iter()
                    .map(|val| {
                        val.as_u64()
                            .and_then(|n| u8::try_from(n).ok())
                            .ok_or_else(bad_value)
                    })
                    .collect::<Result<Vec<_>>>()?;
                atom(&mut self.buffers[6], &bytes)
            }
            _ => return Err(bad_value()),
        };
        let name = intern(&mut self.buffers[1], &mut self.names, node.name());
        let index = u32::try_from(self.buffers[0].len())
            .map_err(|_| "PLAXIS model exceeds the binary format limit")?;
        push(&mut self.buffers[0], &name.to_le_bytes());
        self.buffers[0].push(node.1);
        push(&mut self.buffers[0], &value.to_le_bytes());
        push(&mut self.buffers[8], &index.to_le_bytes());
        push(&mut self.buffers[8], &0u32.to_le_bytes());
        push(&mut self.buffers[8], &(node.4.len() as u32).to_le_bytes());
        let mut attrs = Vec::with_capacity(node.3.len() * 16);
        for (key, value) in &node.3 {
            let key = intern(&mut self.buffers[1], &mut self.names, key);
            let value = intern(&mut self.buffers[5], &mut self.strings, value);
            attrs.extend_from_slice(&key.to_le_bytes());
            attrs.extend_from_slice(&value.to_le_bytes());
        }
        atom(&mut self.buffers[7], &attrs);
        for child in &node.4 {
            self.write(child)?;
        }
        Ok(())
    }

    fn finish(self, mut header: Vec<u8>) -> Vec<u8> {
        for (name, section) in SECTIONS.into_iter().zip(self.buffers) {
            atom(&mut header, name.as_bytes());
            atom(&mut header, &section);
            header.extend_from_slice(b"\r\n");
        }
        header
    }
}

fn sub(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] - b[i])
}

fn scalar(a: Point, b: Point) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}

fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(v: Point) -> Result<Point> {
    let norm = scalar(v, v).sqrt();
    if norm < 1e-12 || !norm.is_finite() {
        return Err("Degenerate PLAXIS edge or face".into());
    }
    Ok(v.map(|x| x / norm))
}

fn ring_normal(points: &[Point]) -> Point {
    let origin = points[0];
    points[1..]
        .windows(2)
        .map(|p| cross(sub(p[0], origin), sub(p[1], origin)))
        .fold([0.0; 3], |a, b| std::array::from_fn(|i| a[i] + b[i]))
}

fn brep(outer: &[Point], holes: &[Vec<Point>]) -> Result<Vec<u8>> {
    let mut rings = std::iter::once(outer.to_vec())
        .chain(holes.iter().cloned())
        .collect::<Vec<_>>();
    if rings.iter().any(|ring| ring.len() < 3) {
        return Err("A PLAXIS polygon needs at least three vertices".into());
    }
    let origin = outer[0];
    let normal = unit(ring_normal(outer))?;
    if rings
        .iter()
        .flatten()
        .any(|&p| scalar(sub(p, origin), normal).abs() > 1e-7)
    {
        return Err("PLAXIS polygon vertices are not coplanar".into());
    }
    // Inner wires must run in the opposite direction to the outer wire.
    for hole in &mut rings[1..] {
        let orientation = scalar(unit(ring_normal(hole))?, normal);
        if orientation > 0. {
            hole.reverse();
        }
    }
    let n = rings.iter().map(Vec::len).sum::<usize>();
    let xaxis = unit(sub(outer[1], origin))?;
    let yaxis = unit(cross(normal, xaxis))?;
    let mut text =
        format!("\nCASCADE Topology V3, (c) Open Cascade\nLocations 0\nCurve2ds 0\nCurves {n}\n");
    let mut lengths = Vec::with_capacity(n);
    for ring in &rings {
        for i in 0..ring.len() {
            let p = ring[i];
            let delta = sub(ring[(i + 1) % ring.len()], p);
            let direction = unit(delta)?;
            lengths.push(scalar(delta, delta).sqrt());
            writeln!(
                text,
                "1 {} {} {} {} {} {} ",
                p[0], p[1], p[2], direction[0], direction[1], direction[2]
            )
            .unwrap();
        }
    }
    text.push_str("Polygon3D 0\nPolygonOnTriangulations 0\nSurfaces 1\n1");
    for axis in [origin, normal, xaxis, yaxis] {
        for value in axis {
            write!(text, " {value}").unwrap();
        }
    }
    let count = 2 * n + rings.len() + 1;
    write!(text, " \nTriangulations 0\n\nTShapes {count}\n").unwrap();
    for p in rings.iter().flatten() {
        write!(
            text,
            "Ve\n1e-07\n{} {} {}\n0 0\n\n0101101\n*\n",
            p[0], p[1], p[2]
        )
        .unwrap();
    }
    let mut offset = 0;
    for ring in &rings {
        for i in 0..ring.len() {
            let a = count - offset - i;
            let b = count - offset - (i + 1) % ring.len();
            let length = lengths[offset + i];
            write!(
                text,
                "Ed\n 1e-07 1 1 0\n1  {} 0 0 {length}\n0\n\n0101000\n+{a} 0 -{b} 0 *\n",
                offset + i + 1
            )
            .unwrap();
        }
        offset += ring.len();
    }
    let mut edge_id = count - n;
    for ring in &rings {
        text.push_str("Wi\n\n0101100\n");
        for _ in ring {
            write!(text, "+{edge_id} 0 ").unwrap();
            edge_id -= 1;
        }
        text.push_str("*\n");
    }
    text.push_str("Fa\n0  1e-07 1 0\n\n1101000\n");
    for wire_id in (2..=rings.len() + 1).rev() {
        write!(text, "+{wire_id} 0 ").unwrap();
    }
    text.push_str("*\n\n+1 0 \n");
    let (version, object_type) = if holes.is_empty() { (2, 15) } else { (1, 17) };
    let wrapper = format!("Version {version}\nObjectType {object_type}\nStatus 1\nOCCObject {}\n{text}NumberOfAxisDefintions 1\nLocalAxisType 1\nPartOfVolume 0\n",text.len());
    Ok(wrapper.encode_utf16().flat_map(u16::to_le_bytes).collect())
}

struct Model {
    header: Vec<u8>,
    root: Node,
    ids: GuidAllocator,
    point: Node,
    point_load: Node,
    beam: Node,
    line_load: Node,
    plate: Node,
    area_load: Node,
    beam_material: Node,
    plate_material: Node,
    materials: Vec<String>,
    beams: usize,
    plates: usize,
    areas: usize,
    lines: usize,
    point_loads: usize,
    bounds: [[f64; 2]; 2],
}

impl Model {
    fn new(title: &str) -> Result<Self> {
        let packed = include_bytes!("direct_seed.json.gz");
        let (header, mut root): (Vec<u8>, Node) =
            serde_json::from_reader(GzDecoder::new(packed.as_slice()))
                .map_err(|e| e.to_string())?;
        root.value("title", title)?;
        let model = root.child_mut("model")?;
        let materials = model.child_mut("materials")?;
        let beam_material = materials.child("beammat")?.clone();
        let plate_material = materials.child("platemat")?.clone();
        materials.4.retain(|material| material.name() == "soilmat");
        let geometry = model.child_mut("geometry")?;
        let point_load = geometry.child("points")?.child("point")?.clone();
        let mut point = point_load.clone();
        point.4.retain(|node| node.name() != "userfeatures");
        let beam = geometry.child("lines")?.4[0].clone();
        let line_load = geometry.child("lines")?.4[1].clone();
        let plate = geometry.child("surfaces")?.4[0].clone();
        let area_load = geometry.child("surfaces")?.4[1].clone();
        for group in ["points", "lines", "surfaces", "remoteobjectinventory"] {
            geometry.child_mut(group)?.4.clear();
        }
        Ok(Self {
            header,
            root,
            ids: GuidAllocator::default(),
            point,
            point_load,
            beam,
            line_load,
            plate,
            area_load,
            beam_material,
            plate_material,
            materials: Vec::new(),
            beams: 0,
            plates: 0,
            areas: 0,
            lines: 0,
            point_loads: 0,
            bounds: [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]],
        })
    }

    fn geometry(&mut self, group: &str) -> Result<&mut Vec<Node>> {
        Ok(&mut self
            .root
            .child_mut("model")?
            .child_mut("geometry")?
            .child_mut(group)?
            .4)
    }

    fn material(&mut self, beam: bool, props: Props<'_>) -> Result<()> {
        let template = if beam {
            &self.beam_material
        } else {
            &self.plate_material
        };
        let mut node = self.ids.duplicate(template);
        let label = props.get("Identification")?;
        node.label(label.to_owned());
        node.value("identification", label)?;
        if props.get("MaterialType")? != "Elastic" {
            return Err("PLAXIS direct export supports elastic material records".into());
        }
        let mut fields = vec![("gamma", 1000.0 * props.num("Gamma")?)];
        if beam {
            if props.get("PredefinedCrossSectionType")? != "Solid rectangular beam" {
                return Err(
                    "PLAXIS direct export currently supports solid rectangular beams".into(),
                );
            }
            fields.extend([
                ("edirect", 1000.0 * props.num("E")?),
                ("height", props.num("Height")?),
                ("width", props.num("Width")?),
            ]);
        } else {
            fields.extend([
                ("e1direct", 1000.0 * props.num("E1")?),
                ("structnu12", props.num("StructNu12")?),
                ("d3d", props.num("d")?),
            ]);
        }
        for (name, value) in fields {
            if node.replace_double(name, value) == 0 {
                return Err(format!("No PLAXIS material field {name}"));
            }
        }
        self.materials.push(node.attr("id")?.to_owned());
        self.root
            .child_mut("model")?
            .child_mut("materials")?
            .4
            .push(node);
        Ok(())
    }

    fn material_id(&self, index: &str) -> Result<String> {
        let index: usize = index
            .strip_prefix("Materials[-")
            .and_then(|s| s.strip_suffix(']'))
            .and_then(|s| s.parse().ok())
            .ok_or("Invalid PLAXIS material reference")?;
        self.materials
            .len()
            .checked_sub(index)
            .and_then(|i| self.materials.get(i))
            .cloned()
            .ok_or_else(|| "Missing PLAXIS material assignment".into())
    }

    fn include_point(&mut self, xyz: Point) {
        for (axis, coordinate) in xyz.into_iter().take(2).enumerate() {
            self.bounds[0][axis] = self.bounds[0][axis].min(coordinate);
            self.bounds[1][axis] = self.bounds[1][axis].max(coordinate);
        }
    }

    fn point(&mut self, xyz: Point, load: Option<[Point; 2]>) -> Result<String> {
        self.include_point(xyz);
        let mut point = self.ids.duplicate(if load.is_some() {
            &self.point_load
        } else {
            &self.point
        });
        if let Some([force, moment]) = load {
            self.point_loads += 1;
            let item = point.child_mut("userfeatures")?.child_mut("pointload")?;
            item.label(format!("PointLoad_{}", self.point_loads));
            for (property, value) in ["fx", "fy", "fz", "mx", "my", "mz"]
                .into_iter()
                .zip(force.into_iter().chain(moment))
            {
                item.value(property, 1000.0 * value)?;
            }
        }
        let points = self.geometry("points")?;
        point.label(format!("Point_{}", points.len() + 1));
        point.xyz(xyz, "")?;
        let id = point.attr("id")?.to_owned();
        points.push(point);
        Ok(id)
    }

    fn line(&mut self, xyz: &[Point], feature: LineFeature) -> Result<()> {
        let &[first, second] = xyz else {
            return Err("A PLAXIS line needs two endpoints".into());
        };
        let beam = matches!(feature, LineFeature::Beam { .. });
        let mut line = self
            .ids
            .duplicate(if beam { &self.beam } else { &self.line_load });
        line.value("first", self.point(first, None)?)?;
        line.value("second", self.point(second, None)?)?;
        if let LineFeature::Beam { material, axis } = feature {
            self.beams += 1;
            let orientation = line.child_mut("axisfunction")?;
            orientation.value("integervalue", 1)?;
            orientation.value("textvalue", "Manual")?;
            for (key, value) in ["axisvectorx", "axisvectory", "axisvectorz"]
                .into_iter()
                .zip(axis)
            {
                line.value(key, value)?;
            }
            let contents = line.child_mut("userfeatures")?.child_mut("beam")?;
            contents.label(format!("Beam_{}", self.beams));
            contents.value("material", material)?;
        } else if let LineFeature::Load(q) = feature {
            let contents = line.child_mut("userfeatures")?.child_mut("lineload")?;
            self.write_line_load(contents, first, q)?;
        }
        let list = self.geometry("lines")?;
        line.label(format!("Line_{}", list.len() + 1));
        list.push(line);
        Ok(())
    }

    fn attach_line_load(&mut self, first: Point, q: [Point; 2]) -> Result<()> {
        let template = self.line_load.child("userfeatures")?.child("lineload")?;
        let mut load = self.ids.duplicate(template);
        self.write_line_load(&mut load, first, q)?;
        let line = self
            .geometry("lines")?
            .last_mut()
            .ok_or("Missing PLAXIS beam")?;
        load.value("parentid", line.attr("id")?.to_owned())?;
        line.child_mut("userfeatures")?.4.push(load);
        Ok(())
    }

    fn write_line_load(&mut self, load: &mut Node, first: Point, q: [Point; 2]) -> Result<()> {
        self.lines += 1;
        load.label(format!("LineLoad_{}", self.lines));
        load.xyz(first, "ref")?;
        for (property, value) in [
            "qx_start", "qy_start", "qz_start", "qx_end", "qy_end", "qz_end",
        ]
        .into_iter()
        .zip(q.into_iter().flatten())
        {
            load.value(property, 1000.0 * value)?;
        }
        Ok(())
    }

    fn polygon_parameters(&mut self, polygon: &mut Node, xyz: &[Point]) -> Result<()> {
        let origin = xyz[0];
        let points = polygon.child_mut("points")?;
        let helper = points.4[0].clone();
        points.4.clear();
        let mut point_ids = Vec::with_capacity(xyz.len());
        for (i, &point) in xyz.iter().enumerate() {
            let mut element = self.ids.duplicate(&helper);
            element.label(format!("HelperPoint_{}", i + 1));
            element.xyz(sub(point, origin), "")?;
            point_ids.push(element.attr("id")?.to_owned());
            points.4.push(element);
        }
        let edges = polygon.child_mut("lines")?;
        let edge = edges.4[0].clone();
        edges.4.clear();
        for (i, first) in point_ids.iter().enumerate() {
            let mut line = self.ids.duplicate(&edge);
            line.label(format!("HelperLine_{}", i + 1));
            line.value("first", first.as_str())?;
            line.value("second", point_ids[(i + 1) % point_ids.len()].as_str())?;
            edges.4.push(line);
        }
        let params = polygon.child_mut("paramdef")?.child_mut("pdpolygon")?;
        let point_bytes = xyz
            .iter()
            .chain(xyz.first())
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>();
        params
            .child_mut("polygonvertices")?
            .compress(&point_bytes)?;
        Ok(())
    }

    fn surface(
        &mut self,
        xyz: &[Point],
        holes: &[Vec<Point>],
        feature: SurfaceFeature,
    ) -> Result<()> {
        let shape = brep(xyz, holes)?;
        for &point in xyz {
            self.include_point(point);
        }
        let mut polygon = self
            .ids
            .duplicate(if matches!(feature, SurfaceFeature::Plate(_)) {
                &self.plate
            } else {
                &self.area_load
            });
        let origin = xyz[0];
        polygon.xyz(origin, "")?;
        let param_type = if holes.is_empty() {
            self.polygon_parameters(&mut polygon, xyz)?;
            "pdpolygon"
        } else {
            // Native cut surfaces carry only a BRep, without polygon sketch points.
            polygon.0 = "surface".into();
            polygon.child_mut("points")?.4.clear();
            polygon.child_mut("lines")?.4.clear();
            let params = polygon.child_mut("paramdef")?.child_mut("pdpolygon")?;
            params.0 = "pdgenericshape".into();
            params.4.retain(|node| node.name() == "occobjectdefinition");
            "pdgenericshape"
        };
        let params = polygon.child_mut("paramdef")?.child_mut(param_type)?;
        params.child_mut("occobjectdefinition")?.compress(&shape)?;
        let contents = polygon.child_mut("userfeatures")?;
        match feature {
            SurfaceFeature::Plate(material) => {
                self.plates += 1;
                let plate = contents.child_mut("plate")?;
                plate.label(format!("Plate_{}", self.plates));
                plate.value("material", material)?;
            }
            SurfaceFeature::Load(q) => {
                self.areas += 1;
                let area = contents.child_mut("surfaceload")?;
                area.label(format!("SurfaceLoad_{}", self.areas));
                area.xyz(origin, "ref")?;
                for (property, value) in ["sigx", "sigy", "sigz"].into_iter().zip(q) {
                    area.value(property, 1000.0 * value)?;
                }
            }
        }
        let surfaces = self.geometry("surfaces")?;
        let prefix = if holes.is_empty() {
            "Polygon"
        } else {
            "Surface"
        };
        polygon.label(format!("{prefix}_{}", surfaces.len() + 1));
        surfaces.push(polygon);
        Ok(())
    }

    fn fit_soil_contour(&mut self) -> Result<()> {
        let [low, high] = self.bounds;
        let margin = (0.2 * (high[0] - low[0]).max(high[1] - low[1])).max(1.0);
        let [x_min, y_min] = low.map(|v| v - margin);
        let [x_max, y_max] = high.map(|v| v + margin);
        let vertices = [
            [x_min, y_min, 0.0],
            [x_max, y_min, 0.0],
            [x_max, y_max, 0.0],
            [x_min, y_max, 0.0],
        ];
        let surface = self.root.child_mut("model")?.child_mut("contoursurface")?;
        surface.value("x", x_min)?;
        surface.value("y", y_min)?;
        for (helper, vertex) in surface.child_mut("points")?.4.iter_mut().zip(vertices) {
            helper.xyz(sub(vertex, vertices[0]), "")?;
        }
        let params = surface.child_mut("paramdef")?.child_mut("pdpolygon")?;
        let ring = vertices
            .iter()
            .chain(vertices.first())
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>();
        params.child_mut("polygonvertices")?.compress(&ring)?;
        params
            .child_mut("occobjectdefinition")?
            .compress(&brep(&vertices, &[])?)?;
        Ok(())
    }
}

enum LineFeature {
    Beam { material: String, axis: Point },
    Load([Point; 2]),
}

enum SurfaceFeature {
    Plate(String),
    Load(Point),
}

fn number(text: &str) -> Result<f64> {
    text.parse::<f64>()
        .ok()
        .filter(|x| x.is_finite())
        .ok_or_else(|| format!("Invalid PLAXIS number {text}"))
}

struct Props<'a>(BTreeMap<&'a str, &'a str>);

impl<'a> Props<'a> {
    fn parse(text: &'a str) -> Result<Self> {
        let mut fields = BTreeMap::new();
        let mut tokens = Vec::new();
        let mut rest = text.trim_start();
        while !rest.is_empty() {
            let (token, tail) = if let Some(quoted) = rest.strip_prefix('"') {
                quoted
                    .split_once('"')
                    .ok_or("Unterminated PLAXIS property")?
            } else {
                rest.split_once(char::is_whitespace).unwrap_or((rest, ""))
            };
            tokens.push(token);
            rest = tail.trim_start();
        }
        if tokens.len() % 2 != 0 {
            return Err("Expected PLAXIS property pairs".into());
        }
        for pair in tokens.chunks_exact(2) {
            if fields.insert(pair[0], pair[1]).is_some() {
                return Err(format!("Duplicate PLAXIS property {}", pair[0]));
            }
        }
        Ok(Self(fields))
    }
    fn get(&self, key: &str) -> Result<&'a str> {
        self.0
            .get(key)
            .copied()
            .ok_or_else(|| format!("Missing PLAXIS property {key}"))
    }
    fn num(&self, key: &str) -> Result<f64> {
        number(self.get(key)?)
    }

    fn vector(&self, [x, y, z]: [&str; 3]) -> Result<Point> {
        let read = |key| self.0.get(key).map_or(Ok(0.), |value| number(value));
        Ok([read(x)?, read(y)?, read(z)?])
    }

    fn line_load(&self) -> Result<[Point; 2]> {
        Ok([
            self.vector(["qx_start", "qy_start", "qz_start"])?,
            self.vector(["qx_end", "qy_end", "qz_end"])?,
        ])
    }
}

fn vertices(source: &str) -> Result<Vec<Point>> {
    let coordinates = source
        .split_whitespace()
        .map(number)
        .collect::<Result<Vec<_>>>()?;
    if coordinates.len() % 3 != 0 {
        return Err("Invalid PLAXIS coordinate list".into());
    }
    Ok(coordinates
        .chunks_exact(3)
        .map(|p| [p[0], p[1], p[2]])
        .collect())
}

#[derive(Debug)]
pub struct Project {
    pub xml: Vec<u8>,
    pub plates: usize,
    pub beams: usize,
    pub area_loads: usize,
    pub line_loads: usize,
    pub point_loads: usize,
}

pub fn project_history() -> &'static [u8] {
    EPOCH
}

pub fn encode(source: &str, title: &str) -> Result<Project> {
    let mut model = Model::new(title)?;
    let mut pending = Vec::new();
    let mut holes = Vec::new();
    let mut axis = [0., 0., 1.];
    let mut beam_start = None;
    for line in source.lines().filter(|s| s.starts_with('_')) {
        let (command, body) = line.split_once(' ').unwrap_or((line, ""));
        match command {
            "_platemat" | "_beammat" => {
                model.material(command == "_beammat", Props::parse(body)?)?
            }
            "_line" | "_surface" => {
                beam_start = None;
                axis = [0., 0., 1.];
                pending = vertices(body)?;
                holes.clear();
            }
            "_surface_rings" => {
                beam_start = None;
                let rings: Vec<Vec<Point>> =
                    serde_json::from_str(body).map_err(|e| e.to_string())?;
                let mut rings = rings.into_iter();
                pending = rings.next().ok_or("Missing PLAXIS outer ring")?;
                holes = rings.collect();
            }
            "_setproperties" => {
                let props = Props::parse(
                    body.strip_prefix("Lines[-1] ")
                        .ok_or("Unsupported PLAXIS orientation object")?,
                )?;
                if props.get("AxisFunction")? != "Manual" {
                    return Err("Unsupported PLAXIS orientation function".into());
                }
                axis = [
                    props.num("AxisVectorX")?,
                    props.num("AxisVectorY")?,
                    props.num("AxisVectorZ")?,
                ];
            }
            "_set" => {
                let (feature, index) = body
                    .split_once(' ')
                    .ok_or("Invalid PLAXIS material assignment")?;
                let material = model.material_id(index)?;
                match feature {
                    "Lines[-1].Beam.Material" => {
                        model.line(&pending, LineFeature::Beam { material, axis })?;
                        beam_start = pending.first().copied();
                    }
                    "Surfaces[-1].Plate.Material" => {
                        model.surface(&pending, &holes, SurfaceFeature::Plate(material))?
                    }
                    _ => return Err(format!("Unsupported PLAXIS assignment {feature}")),
                }
                pending.clear();
            }
            "_lineload" if body.starts_with("Lines[-1] ") => {
                let first = beam_start
                    .take()
                    .ok_or("Missing preceding unloaded PLAXIS beam")?;
                let props = Props::parse(&body["Lines[-1] ".len()..])?;
                model.attach_line_load(first, props.line_load()?)?;
            }
            "_surfload" | "_lineload" | "_pointload" => {
                let end = body.rfind(')').ok_or("Missing PLAXIS load geometry")?;
                let xyz = vertices(&body[..=end].replace(['(', ')'], " "))?;
                let props = Props::parse(&body[end + 1..])?;
                match command {
                    "_surfload" => {
                        let q = props.vector(["sigx", "sigy", "sigz"])?;
                        model.surface(&xyz, &[], SurfaceFeature::Load(q))?
                    }
                    "_lineload" => {
                        beam_start = None;
                        model.line(&xyz, LineFeature::Load(props.line_load()?))?;
                    }
                    _ => {
                        let &[point] = xyz.as_slice() else {
                            return Err("A PLAXIS point load needs one point".into());
                        };
                        let force = props.vector(["Fx", "Fy", "Fz"])?;
                        let moment = props.vector(["Mx", "My", "Mz"])?;
                        model.point(point, Some([force, moment]))?;
                    }
                }
            }
            "_surfload_rings" => {
                let (rings, q): (Vec<Vec<Point>>, Point) =
                    serde_json::from_str(body).map_err(|e| e.to_string())?;
                let (outer, holes) = rings.split_first().ok_or("Missing PLAXIS outer ring")?;
                if q.iter().any(|x| !x.is_finite()) {
                    return Err("Invalid PLAXIS surface load".into());
                }
                model.surface(outer, holes, SurfaceFeature::Load(q))?;
            }
            "_gotostructures" | "_plate" | "_beam" => {}
            _ => {
                return Err(format!(
                    "Unsupported PLAXIS direct export command {command}"
                ))
            }
        }
    }
    if !pending.is_empty() || model.plates + model.beams == 0 {
        return Err("The PLAXIS source does not contain an assigned structure".into());
    }
    model.fit_soil_contour()?;
    let mut state = State::default();
    state.write(&model.root)?;
    Ok(Project {
        xml: state.finish(model.header),
        plates: model.plates,
        beams: model.beams,
        area_loads: model.areas,
        line_loads: model.lines,
        point_loads: model.point_loads,
    })
}
