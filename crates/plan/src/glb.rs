//! A model as a binary glTF 2.0 file, which Android's and iPhone's 3D
//! libraries read as it is.

use serde_json::{Value, json};

use crate::Model;

const FLOAT: u32 = 5126;
const UNSIGNED_INT: u32 = 5125;
const ARRAY_BUFFER: u32 = 34962;
const ELEMENT_ARRAY_BUFFER: u32 = 34963;

/// A colour channel as people pick it (sRGB) in the linear light glTF
/// expects. Without this every colour comes out much paler.
fn linear(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

/// The model as the bytes of a `.glb` file. The parts' colours are sRGB;
/// their alpha is kept as it is.
pub fn glb(model: &Model) -> Vec<u8> {
    let parts: Vec<_> = model
        .parts
        .iter()
        .filter(|part| !part.indices.is_empty())
        .collect();
    let mut bin: Vec<u8> = Vec::new();
    let (mut views, mut accessors, mut primitives, mut materials) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut view = |bin: &mut Vec<u8>, bytes: Vec<u8>, target: u32| -> usize {
        views.push(json!({
            "buffer": 0, "byteOffset": bin.len(), "byteLength": bytes.len(), "target": target,
        }));
        bin.extend(bytes);
        views.len() - 1
    };
    let floats = |values: &[[f32; 3]]| -> Vec<u8> {
        values
            .iter()
            .flatten()
            .flat_map(|value| value.to_le_bytes())
            .collect()
    };
    for (number, part) in parts.iter().enumerate() {
        let (mut low, mut high) = (part.positions[0], part.positions[0]);
        for p in &part.positions {
            for axis in 0..3 {
                low[axis] = low[axis].min(p[axis]);
                high[axis] = high[axis].max(p[axis]);
            }
        }
        let positions = view(&mut bin, floats(&part.positions), ARRAY_BUFFER);
        let normals = view(&mut bin, floats(&part.normals), ARRAY_BUFFER);
        let indices = view(
            &mut bin,
            part.indices.iter().flat_map(|i| i.to_le_bytes()).collect(),
            ELEMENT_ARRAY_BUFFER,
        );
        let first = accessors.len();
        accessors.push(json!({
            "bufferView": positions, "componentType": FLOAT, "count": part.positions.len(),
            "type": "VEC3", "min": low, "max": high,
        }));
        accessors.push(json!({
            "bufferView": normals, "componentType": FLOAT, "count": part.normals.len(), "type": "VEC3",
        }));
        accessors.push(json!({
            "bufferView": indices, "componentType": UNSIGNED_INT, "count": part.indices.len(),
            "type": "SCALAR",
        }));
        primitives.push(json!({
            "attributes": { "POSITION": first, "NORMAL": first + 1 },
            "indices": first + 2,
            "material": number,
        }));
        materials.push(json!({
            "pbrMetallicRoughness": {
                "baseColorFactor": [
                    linear(part.color[0]), linear(part.color[1]), linear(part.color[2]), part.color[3],
                ],
                "metallicFactor": 0.0, "roughnessFactor": 0.85,
            },
            "alphaMode": if part.color[3] < 1.0 { "BLEND" } else { "OPAQUE" },
            "doubleSided": part.double_sided,
        }));
    }

    let mut document = json!({
        "asset": { "version": "2.0", "generator": "lafamilia-plan" },
        "scene": 0,
    });
    if parts.is_empty() {
        document["scenes"] = json!([{ "nodes": [] }]);
    } else {
        document["scenes"] = json!([{ "nodes": [0] }]);
        document["nodes"] = json!([{ "mesh": 0, "name": "home" }]);
        document["meshes"] = json!([{ "primitives": primitives }]);
        document["materials"] = Value::Array(materials);
        document["accessors"] = Value::Array(accessors);
        document["bufferViews"] = Value::Array(views);
        document["buffers"] = json!([{ "byteLength": bin.len() }]);
    }
    let mut text = document.to_string().into_bytes();
    // Each chunk ends on a multiple of four bytes.
    text.resize(text.len().next_multiple_of(4), b' ');

    let chunks = 8 + text.len() + if bin.is_empty() { 0 } else { 8 + bin.len() };
    let mut file = Vec::with_capacity(12 + chunks);
    file.extend(b"glTF");
    file.extend(2u32.to_le_bytes());
    file.extend(((12 + chunks) as u32).to_le_bytes());
    file.extend((text.len() as u32).to_le_bytes());
    file.extend(b"JSON");
    file.extend(text);
    if !bin.is_empty() {
        file.extend((bin.len() as u32).to_le_bytes());
        file.extend(b"BIN\0");
        file.extend(bin);
    }
    file
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Outline, Plan, Point, Room, model};

    fn u32_at(bytes: &[u8], at: usize) -> usize {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
    }

    #[test]
    fn the_file_says_what_it_holds() {
        let plan = Plan {
            rooms: vec![Room {
                id: "room".to_owned(),
                level: 0,
                outline: Outline::rectangle(Point::new(0, 0), 400, 300).unwrap(),
                height: 250,
                openings: Vec::new(),
                furniture: Vec::new(),
            }],
        };
        let model = model(&plan, None, None);
        let file = glb(&model);
        assert_eq!(&file[0..4], b"glTF");
        assert_eq!(u32_at(&file, 8), file.len());
        let text = u32_at(&file, 12);
        assert_eq!(text % 4, 0);
        assert_eq!(&file[16..20], b"JSON");
        let document: Value = serde_json::from_slice(&file[20..20 + text]).unwrap();
        let bin = u32_at(&file, 20 + text);
        assert_eq!(&file[24 + text..28 + text], b"BIN\0");
        assert_eq!(28 + text + bin, file.len());
        assert_eq!(document["buffers"][0]["byteLength"], bin);

        // Every accessor lies inside its view, every view inside the buffer.
        for accessor in document["accessors"].as_array().unwrap() {
            let view = &document["bufferViews"][accessor["bufferView"].as_u64().unwrap() as usize];
            let each = if accessor["type"] == "VEC3" { 12 } else { 4 };
            assert_eq!(
                accessor["count"].as_u64().unwrap() * each,
                view["byteLength"].as_u64().unwrap()
            );
            assert!(
                view["byteOffset"].as_u64().unwrap() + view["byteLength"].as_u64().unwrap()
                    <= bin as u64
            );
        }
        let primitives = document["meshes"][0]["primitives"].as_array().unwrap();
        assert_eq!(primitives.len(), model.parts.len());
        assert_eq!(
            document["materials"].as_array().unwrap().len(),
            model.parts.len()
        );
        assert_eq!(document["accessors"][0]["max"], json!([4.0, 0.0, 3.0]));
    }

    #[test]
    fn colours_are_written_in_linear_light() {
        assert_eq!(linear(0.0), 0.0);
        assert!((linear(1.0) - 1.0).abs() < 1e-6);
        assert!((linear(0.5) - 0.214).abs() < 1e-3);
    }

    #[test]
    fn a_home_without_rooms_is_an_empty_scene() {
        let file = glb(&Model::default());
        let text = u32_at(&file, 12);
        assert_eq!(20 + text, file.len());
        let document: Value = serde_json::from_slice(&file[20..]).unwrap();
        assert_eq!(document["scenes"][0]["nodes"], json!([]));
    }
}
