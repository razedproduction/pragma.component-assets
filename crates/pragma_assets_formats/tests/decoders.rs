//! Built-in decoders on generated inputs: valid files, schema violations and limits.
// clippy.toml allows unwrap in `#[test]` functions; the shared fixtures below are not.
#![allow(clippy::unwrap_used)]
use pragma_assets_core::{LoadCx, Loader, Path, ServerConfig, Stage};
use pragma_assets_formats::*;

fn path(s: &str) -> Path {
    Path::new(s).unwrap()
}

// --- PNG ---

fn encode(
    size: [u32; 2],
    color: png::ColorType,
    depth: png::BitDepth,
    srgb: bool,
    palette: Option<&[u8]>,
    data: &[u8],
) -> Vec<u8> {
    let mut out = vec![];
    let mut e = png::Encoder::new(&mut out, size[0], size[1]);
    e.set_color(color);
    e.set_depth(depth);
    if srgb {
        e.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    }
    if let Some(p) = palette {
        e.set_palette(p.to_vec());
    }
    let mut w = e.write_header().unwrap();
    w.write_image_data(data).unwrap();
    w.finish().unwrap();
    out
}

fn png(bytes: &[u8], config: &ServerConfig) -> Result<Image, Stage> {
    Png.decode(bytes, &LoadCx::new(&path("/t.png"), config, &[]))
}

#[test]
fn png_layouts() {
    let c = ServerConfig::default();
    let rgb = encode(
        [2, 1],
        png::ColorType::Rgb,
        png::BitDepth::Eight,
        true,
        None,
        &[1, 2, 3, 4, 5, 6],
    );
    assert!(Png.sniff(&rgb));
    assert_eq!(
        png(&rgb, &c),
        Ok(Image {
            size: [2, 1],
            color: ColorType::Rgb,
            depth: BitDepth::Eight,
            srgb: true,
            bytes: vec![1, 2, 3, 4, 5, 6],
        })
    );

    let gray16 = encode(
        [1, 1],
        png::ColorType::Grayscale,
        png::BitDepth::Sixteen,
        false,
        None,
        &[0x12, 0x34],
    );
    let image = png(&gray16, &c).unwrap();
    assert_eq!(
        (image.color, image.depth, image.srgb),
        (ColorType::Gray, BitDepth::Sixteen, false)
    );
    assert_eq!(image.bytes, [0x12, 0x34]);

    // Two-bit palette indices 0 and 1, expanded to RGB.
    let indexed = encode(
        [2, 1],
        png::ColorType::Indexed,
        png::BitDepth::Two,
        false,
        Some(&[10, 20, 30, 40, 50, 60]),
        &[0b0001_0000],
    );
    let image = png(&indexed, &c).unwrap();
    assert_eq!(
        (image.color, image.depth),
        (ColorType::Rgb, BitDepth::Eight)
    );
    assert_eq!(image.bytes, [10, 20, 30, 40, 50, 60]);
    assert_eq!(image.color.channels(), 3);
}

#[test]
fn png_limits_and_corruption() {
    let c = ServerConfig::default();
    let data = vec![7; 4 * 4 * 4];
    let rgba = encode(
        [4, 4],
        png::ColorType::Rgba,
        png::BitDepth::Eight,
        false,
        None,
        &data,
    );
    assert_eq!(png(&rgba, &c).map(|i| i.bytes.len()), Ok(64));
    for limited in [
        ServerConfig {
            max_image_edge: 3,
            ..c
        },
        ServerConfig {
            max_image_pixels: 15,
            ..c
        },
        ServerConfig {
            max_decoded_bytes: 63,
            ..c
        },
        ServerConfig {
            max_file_bytes: rgba.len() - 1,
            ..c
        },
    ] {
        assert_eq!(png(&rgba, &limited), Err(Stage::Validate), "{limited:?}");
    }
    assert_eq!(png(&rgba[..rgba.len() - 20], &c), Err(Stage::Decode));
    assert_eq!(png(b"\x89PNG\r\n\x1a\nnot a png", &c), Err(Stage::Decode));
}

// --- Fonts ---

#[test]
fn fonts() {
    let c = ServerConfig::default();
    let font = path("/f.otf");
    let cx = LoadCx::new(&font, &c, &[]);
    for tag in [&b"OTTO"[..], b"\0\x01\0\0", b"true"] {
        let mut bytes = tag.to_vec();
        bytes.resize(12, 0);
        assert!(Font.sniff(&bytes));
        assert_eq!(Font.decode(&bytes, &cx), Ok(FontBytes(bytes.clone())));
    }
    assert_eq!(Font.decode(b"OTTO", &cx), Err(Stage::Decode));
    assert_eq!(Font.decode(b"wOFF00000000", &cx), Err(Stage::Decode));
    let small = ServerConfig {
        max_file_bytes: 11,
        ..c
    };
    let cx = LoadCx::new(&font, &small, &[]);
    assert_eq!(Font.decode(b"OTTO00000000", &cx), Err(Stage::Validate));
}

// --- glTF ---

/// Positions of one triangle, its UVs and u16 indices, padded to 68 bytes.
fn triangle_bin(indices: [u16; 3]) -> Vec<u8> {
    let mut b = vec![];
    for v in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
        b.extend(v.iter().flat_map(|x| x.to_le_bytes()));
    }
    for v in [[0.0f32, 0.0], [1.0, 0.0], [0.0, 1.0]] {
        b.extend(v.iter().flat_map(|x| x.to_le_bytes()));
    }
    b.extend(indices.iter().flat_map(|x| x.to_le_bytes()));
    b.resize(68, 0);
    b
}

const TRIANGLE: &str = r#"{
  "asset": {"version": "2.0"},
  "buffers": [{"uri": "tri%20data.bin", "byteLength": 68}],
  "bufferViews": [
    {"buffer": 0, "byteOffset": 0, "byteLength": 36},
    {"buffer": 0, "byteOffset": 36, "byteLength": 24},
    {"buffer": 0, "byteOffset": 60, "byteLength": 6}
  ],
  "accessors": [
    {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3",
     "min": [0, 0, 0], "max": [1, 1, 0]},
    {"bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC2"},
    {"bufferView": 2, "componentType": 5123, "count": 3, "type": "SCALAR"}
  ],
  "images": [{"uri": "tex.png"}],
  "textures": [{"source": 0}],
  "materials": [{"pbrMetallicRoughness": {"baseColorTexture": {"index": 0},
                 "metallicFactor": 0.5}}],
  "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "TEXCOORD_0": 1},
                              "indices": 2, "material": 0, "mode": 4}]}],
  "nodes": [{"children": [1]}, {"mesh": 0, "translation": [1, 2, 3]}],
  "scenes": [{"nodes": [0]}],
  "scene": 0
}"#;

fn gltf(json: &str, bin: &[u8], config: &ServerConfig) -> Result<GltfScene, Stage> {
    let p = path("/m/tri.gltf");
    let deps = Gltf.dependencies(json.as_bytes(), &LoadCx::new(&p, config, &[]))?;
    let inputs: Vec<_> = deps.iter().map(|_| bin.to_vec()).collect();
    Gltf.decode(json.as_bytes(), &LoadCx::new(&p, config, &inputs))
}

#[test]
fn gltf_triangle() {
    let c = ServerConfig::default();
    let p = path("/m/tri.gltf");
    let deps = Gltf
        .dependencies(TRIANGLE.as_bytes(), &LoadCx::new(&p, &c, &[]))
        .unwrap();
    assert_eq!(deps, [path("/m/tri data.bin")]);
    let scene = gltf(TRIANGLE, &triangle_bin([0, 1, 2]), &c).unwrap();
    assert!(scene.skins.is_empty() && scene.animations.is_empty());
    assert!(scene.nodes.iter().all(|n| n.skin.is_none()));
    let mesh = &scene.meshes[0][0];
    assert!(mesh.joints.is_empty() && mesh.weights.is_empty());
    assert_eq!(
        mesh.positions,
        [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
    );
    assert_eq!(mesh.uv, [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]);
    assert_eq!(mesh.indices, [0, 1, 2]);
    assert!(mesh.normals.is_empty() && mesh.tangents.is_empty() && mesh.colors.is_empty());
    assert_eq!(mesh.material, Some(0));
    assert_eq!(scene.images, [path("/m/tex.png")]);
    let textures = &scene.materials[0].textures;
    assert_eq!(textures.base_color, Some(path("/m/tex.png")));
    assert_eq!(textures.normal, None);
    assert_eq!(scene.materials[0].metallic, 0.5);
    assert_eq!(scene.roots, [0]);
    assert_eq!(scene.nodes[0].children, [1]);
    assert_eq!(scene.nodes[1].mesh, Some(0));
    assert_eq!(scene.nodes[1].matrix[3], [1.0, 2.0, 3.0, 1.0]);
}

fn glb_bytes(document: &str, bin: &[u8]) -> Vec<u8> {
    let mut json = document
        .replace(r#""uri": "tri%20data.bin", "#, "")
        .into_bytes();
    json.resize(json.len().next_multiple_of(4), b' ');
    let total = 28usize
        .checked_add(json.len())
        .and_then(|n| n.checked_add(bin.len()))
        .unwrap();
    let mut glb = b"glTF".to_vec();
    for word in [2, total, json.len(), 0x4E4F_534A] {
        glb.extend((word as u32).to_le_bytes());
    }
    glb.extend(&json);
    glb.extend((bin.len() as u32).to_le_bytes());
    glb.extend(0x004E_4942u32.to_le_bytes());
    glb.extend(bin);
    glb
}

#[test]
fn glb_container() {
    let glb = glb_bytes(TRIANGLE, &triangle_bin([2, 1, 0]));
    assert!(Gltf.sniff(&glb));
    let c = ServerConfig::default();
    let p = path("/m/tri.glb");
    let cx = LoadCx::new(&p, &c, &[]);
    assert_eq!(Gltf.dependencies(&glb, &cx), Ok(vec![]));
    assert_eq!(
        Gltf.decode(&glb, &cx).unwrap().meshes[0][0].indices,
        [2, 1, 0]
    );
}

#[test]
fn gltf_rejections() {
    let c = ServerConfig::default();
    let bin = triangle_bin([0, 1, 2]);
    let edit = |from: &str, to: &str| {
        assert!(TRIANGLE.contains(from), "{from}");
        TRIANGLE.replace(from, to)
    };
    let same = TRIANGLE.to_owned();
    let cases = [
        (
            "index out of range",
            same.clone(),
            triangle_bin([0, 1, 3]),
            c,
        ),
        (
            "cycle",
            edit(
                r#"{"mesh": 0, "translation""#,
                r#"{"children": [0], "mesh": 0, "translation""#,
            ),
            bin.clone(),
            c,
        ),
        (
            "depth",
            same.clone(),
            bin.clone(),
            ServerConfig { max_depth: 1, ..c },
        ),
        (
            "vertices",
            same.clone(),
            bin.clone(),
            ServerConfig {
                max_vertices: 2,
                ..c
            },
        ),
        (
            "indices",
            same.clone(),
            bin.clone(),
            ServerConfig {
                max_indices: 2,
                ..c
            },
        ),
        (
            "references",
            same.clone(),
            bin.clone(),
            ServerConfig {
                max_references: 0,
                ..c
            },
        ),
        (
            "lines",
            edit(r#""mode": 4"#, r#""mode": 1"#),
            bin.clone(),
            c,
        ),
        (
            "required extension",
            edit(
                r#""scene": 0"#,
                r#""scene": 0, "extensionsRequired": ["KHR_draco_mesh_compression"]"#,
            ),
            bin.clone(),
            c,
        ),
        (
            "data URI image",
            edit(
                r#"{"uri": "tex.png"}"#,
                r#"{"uri": "data:image/png;base64,AAAA"}"#,
            ),
            bin.clone(),
            c,
        ),
        (
            "buffer view image",
            edit(
                r#"{"uri": "tex.png"}"#,
                r#"{"bufferView": 2, "mimeType": "image/png"}"#,
            ),
            bin.clone(),
            c,
        ),
        (
            "parent escape",
            edit("tex.png", "../tex.png"),
            bin.clone(),
            c,
        ),
        ("bad escape", edit("tex.png", "tex%zz.png"), bin.clone(), c),
        ("short buffer", same.clone(), bin[..60].to_vec(), c),
        (
            "view past buffer",
            edit(
                r#""byteOffset": 60, "byteLength": 6"#,
                r#""byteOffset": 64, "byteLength": 6"#,
            ),
            bin.clone(),
            c,
        ),
        (
            "sparse",
            edit(
                r#""count": 3, "type": "VEC2"}"#,
                r#""count": 3, "type": "VEC2", "sparse": {"count": 1,
                  "indices": {"bufferView": 2, "componentType": 5123},
                  "values": {"bufferView": 1}}}"#,
            ),
            bin.clone(),
            c,
        ),
    ];
    for (name, json, bin, config) in cases {
        assert_eq!(
            gltf(&json, &bin, &config).map(|_| ()),
            Err(Stage::Validate),
            "{name}"
        );
    }
    assert_eq!(gltf("{", &bin, &c).map(|_| ()), Err(Stage::Decode));
    // A missing external input is a schema failure at decode time.
    let p = path("/m/tri.gltf");
    assert_eq!(
        Gltf.decode(TRIANGLE.as_bytes(), &LoadCx::new(&p, &c, &[]))
            .map(|_| ()),
        Err(Stage::Validate)
    );
}

// Two joints in reverse hierarchy order, with an animated helper between them.
fn animated() -> (String, Vec<u8>) {
    let json = r#"{
  "asset": {"version": "2.0"},
  "buffers": [{"uri": "tri%20data.bin", "byteLength": 308}],
  "bufferViews": [
    {"buffer": 0, "byteOffset": 0, "byteLength": 36},
    {"buffer": 0, "byteOffset": 36, "byteLength": 24},
    {"buffer": 0, "byteOffset": 60, "byteLength": 6},
        {"buffer":0,"byteOffset":68,"byteLength":12},
        {"buffer":0,"byteOffset":80,"byteLength":12},
        {"buffer":0,"byteOffset":92,"byteLength":128},
        {"buffer":0,"byteOffset":220,"byteLength":8},
        {"buffer":0,"byteOffset":228,"byteLength":72},
        {"buffer":0,"byteOffset":300,"byteLength":8}
  ],
  "accessors": [
    {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3",
     "min": [0, 0, 0], "max": [1, 1, 0]},
    {"bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC2"},
    {"bufferView": 2, "componentType": 5123, "count": 3, "type": "SCALAR"},
        {"bufferView":3,"componentType":5121,"count":3,"type":"VEC4"},
        {"bufferView":4,"componentType":5121,"normalized":true,"count":3,"type":"VEC4"},
        {"bufferView":5,"componentType":5126,"count":2,"type":"MAT4"},
        {"bufferView":6,"componentType":5126,"count":2,"type":"SCALAR","min":[0],"max":[1]},
        {"bufferView":7,"componentType":5126,"count":6,"type":"VEC3"},
        {"bufferView":8,"componentType":5120,"normalized":true,"count":2,"type":"VEC4"}
  ],
  "images": [{"uri": "tex.png"}],
  "textures": [{"source": 0}],
  "materials": [{"pbrMetallicRoughness": {"baseColorTexture": {"index": 0},
                 "metallicFactor": 0.5}}],
  "meshes": [{"primitives": [{"attributes": {"POSITION": 0,"JOINTS_0":3,"WEIGHTS_0":4, "TEXCOORD_0": 1},
                              "indices": 2, "material": 0, "mode": 4}]}],
  "nodes": [{"children":[1,3],"name":"root"},{"children":[2],"scale":[-1,1,1]},{},{"mesh":0,"skin":0, "translation": [1, 2, 3]}],
  "scenes": [{"nodes": [0]}],
  "scene": 0,
        "skins":[{"name":"arm","joints":[2,0],"skeleton":0,"inverseBindMatrices":5}],
        "animations":[{"name":"wave","samplers":[
            {"input":6,"output":7,"interpolation":"CUBICSPLINE"},
            {"input":6,"output":8,"interpolation":"STEP"}],
            "channels":[{"sampler":0,"target":{"node":1,"path":"translation"}},
                        {"sampler":1,"target":{"node":2,"path":"rotation"}}]}]
}"#.to_owned();
    let mut bin = triangle_bin([0, 1, 2]);
    for _ in 0..3 {
        bin.extend([1, 0, 0, 0]);
    }
    for _ in 0..3 {
        bin.extend([255, 0, 0, 0]);
    }
    for x in [-2., 0.] {
        bin.extend(
            [
                1f32, 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., x, 0., 0., 1.,
            ]
            .into_iter()
            .flat_map(f32::to_le_bytes),
        );
    }
    bin.extend([0f32, 1.].into_iter().flat_map(f32::to_le_bytes));
    bin.extend((0u8..18).flat_map(|x| f32::from(x).to_le_bytes()));
    bin.extend([0, 0, 0, 127, 0, 127, 0, 0]);
    (json, bin)
}

#[test]
fn skin_and_clip() {
    let (json, bin) = animated();
    let c = ServerConfig::default();
    let s = gltf(&json, &bin, &c).unwrap();
    let path = path("/m/arm.glb");
    let glb = glb_bytes(&json, &bin);
    assert_eq!(Gltf.decode(&glb, &LoadCx::new(&path, &c, &[])).unwrap(), s);
    assert_eq!(s.nodes[0].name.as_deref(), Some("root"));
    assert_eq!(s.nodes[1].trs.as_ref().unwrap().scale, [-1., 1., 1.]);
    assert_eq!(s.nodes[3].skin, Some(0));
    assert_eq!(s.meshes[0][0].joints, [[1, 0, 0, 0]; 3]);
    assert_eq!(s.meshes[0][0].weights, [[1., 0., 0., 0.]; 3]);
    let skin = &s.skins[0];
    assert_eq!(skin.name.as_deref(), Some("arm"));
    assert_eq!(skin.skeleton, Some(0));
    assert_eq!(skin.joints, [2, 0]);
    assert_eq!(skin.inverse_bind_matrices[0][3], [-2., 0., 0., 1.]);
    let clip = &s.animations[0];
    assert_eq!(clip.name.as_deref(), Some("wave"));
    let t = &clip.tracks[0];
    assert_eq!(t.node, 1);
    assert_eq!(t.times, [0., 1.]);
    assert_eq!(t.interpolation, Interpolation::CubicSpline);
    assert!(matches!(&t.values,Values::Translation(v) if v.len()==6 && v[4]==[12.,13.,14.]));
    assert_eq!(clip.tracks[1].interpolation, Interpolation::Step);
    assert_eq!(
        clip.tracks[1].values,
        Values::Rotation(vec![[0., 0., 0., 1.], [0., 1., 0., 0.]])
    );
    let defaults = json
        .replace(r#","skeleton":0,"inverseBindMatrices":5"#, "")
        .replace(r#","interpolation":"CUBICSPLINE""#, "")
        .replace("\"count\":6", "\"count\":2")
        .replace("\"translation\"}", "\"scale\"}");
    let d = gltf(&defaults, &bin, &c).unwrap();
    assert_eq!(d.skins[0].skeleton, None);
    assert_eq!(
        d.skins[0].inverse_bind_matrices,
        [skin.inverse_bind_matrices[1]; 2]
    );
    assert_eq!(
        d.animations[0].tracks[0].interpolation,
        Interpolation::Linear
    );
    assert!(matches!(&d.animations[0].tracks[0].values,Values::Scale(v) if v.len()==2));
}

#[test]
fn invalid_skins_and_clips() {
    let (json, bin) = animated();
    let c = ServerConfig::default();
    for (from, to) in [
        (r#""skin":0"#, r#""skin":9"#),
        (r#""mesh":0,"#, ""),
        ("[2,0]", "[2,2]"),
        ("[2,0]", "[]"),
        ("[2,0]", "[2,9]"),
        (r#""skeleton":0"#, r#""skeleton":1"#),
        ("MAT4", "VEC4"),
        (r#""count":2,"type":"MAT4""#, r#""count":1,"type":"MAT4""#),
        (r#","WEIGHTS_0":4"#, ""),
        (r#","JOINTS_0":3,"WEIGHTS_0":4"#, ""),
        ("JOINTS_0", "JOINTS_1"),
        ("true", "false"),
        (r#""node":1"#, r#""node":77"#),
        ("rotation", "unknown"),
        ("rotation", "weights"),
        (r#""sampler":1"#, r#""sampler":7"#),
        (
            r#""sampler":1,"target":{"node":2,"path":"rotation""#,
            r#""sampler":0,"target":{"node":1,"path":"translation""#,
        ),
        (r#""input":6"#, r#""input":7"#),
        (r#""count":6"#, r#""count":5"#),
        ("CUBICSPLINE", "LINEAR"),
        (
            r#""scale":[-1,1,1]"#,
            r#""matrix":[1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1]"#,
        ),
    ] {
        assert!(json.contains(from));
        assert!(
            gltf(&json.replace(from, to), &bin, &c) == Err(Stage::Validate),
            "{from} -> {to}"
        );
    }
    for (offset, bytes) in [
        (68, vec![2]),
        (80, vec![0]),
        (303, vec![0]),
        (92, f32::NAN.to_le_bytes().to_vec()),
        (220, (-1f32).to_le_bytes().to_vec()),
        (224, vec![0; 4]),
        (224, f32::INFINITY.to_le_bytes().to_vec()),
        (228, f32::NAN.to_le_bytes().to_vec()),
    ] {
        let mut bad = bin.clone();
        for (byte, value) in bad.iter_mut().skip(offset).zip(bytes) {
            *byte = value;
        }
        assert_eq!(gltf(&json, &bad, &c), Err(Stage::Validate), "byte {offset}");
    }
}

#[test]
fn shared_bind_accessor_charges_each_decoded_palette() {
    let (json, bin) = animated();
    let skin = r#"{"joints":[2,0],"inverseBindMatrices":5},"#;
    let json = json.replace(r#""skins":["#, &format!(r#""skins":[{}"#, skin.repeat(64)));
    let config = ServerConfig {
        max_decoded_bytes: json.len() + bin.len(),
        ..ServerConfig::default()
    };
    assert_eq!(gltf(&json, &bin, &config), Err(Stage::Validate));
    assert_eq!(
        gltf(&json, &bin, &ServerConfig::default())
            .unwrap()
            .skins
            .len(),
        65
    );
}
