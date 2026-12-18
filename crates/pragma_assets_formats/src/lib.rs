//! Built-in loaders and their renderer-independent output (DECISIONS #5, #8, #9): PNG to
//! [`Image`], glTF 2.0 to [`GltfScene`], TrueType and OpenType files to [`FontBytes`].
//!
//! Every loader checks the limits of [`ServerConfig`] before it allocates and reports a
//! violation as [`Stage::Validate`].
//!
//! ```
//! use pragma_assets_core::{LoadCx, Loader, Path, ServerConfig, Stage};
//! use pragma_assets_formats::Gltf;
//!
//! let json = br#"{"asset":{"version":"2.0"},"buffers":[{"uri":"mesh%20data.bin","byteLength":4}]}"#;
//! let path = Path::new("/models/box.gltf")?;
//! let config = ServerConfig::default();
//! let deps = Gltf.dependencies(json, &LoadCx::new(&path, &config, &[]))?;
//! assert_eq!(deps[0].name(), "/models/mesh data.bin");
//! let inputs = [vec![0; 4]];
//! let scene = Gltf.decode(json, &LoadCx::new(&path, &config, &inputs))?;
//! assert!(scene.skins.is_empty() && scene.animations.is_empty());
//! # Ok::<(), Stage>(())
//! ```
#![forbid(unsafe_code)]
use pragma_assets_core::*;
use std::io::Cursor;

mod animation;
pub use animation::*;

/// Channels of a decoded image.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ColorType {
    /// Luminance.
    Gray,
    /// Luminance and alpha.
    GrayAlpha,
    /// Red, green, blue.
    Rgb,
    /// Red, green, blue, alpha.
    Rgba,
}

impl ColorType {
    /// Samples per pixel.
    pub fn channels(self) -> usize {
        match self {
            Self::Gray => 1,
            Self::GrayAlpha => 2,
            Self::Rgb => 3,
            Self::Rgba => 4,
        }
    }
}

/// Bits per sample of a decoded image.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BitDepth {
    /// One byte per sample.
    Eight,
    /// Two bytes per sample, big-endian as in PNG.
    Sixteen,
}

/// A decoded image: palettes and sub-byte depths are expanded, rows are tightly packed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    /// Width and height in pixels.
    pub size: [u32; 2],
    /// Channel layout.
    pub color: ColorType,
    /// Sample precision.
    pub depth: BitDepth,
    /// The file declared sRGB with an `sRGB` chunk.
    pub srgb: bool,
    /// Rows top to bottom.
    pub bytes: Vec<u8>,
}

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// PNG, 1 to 16 bits per sample, every color type (the `png` crate).
#[derive(Clone, Copy, Debug, Default)]
pub struct Png;

impl Loader for Png {
    type Output = Image;

    fn extensions(&self) -> &[&str] {
        &["png"]
    }

    fn sniff(&self, header: &[u8]) -> bool {
        header.starts_with(PNG_SIGNATURE)
    }

    fn decode(&self, bytes: &[u8], cx: &LoadCx<'_>) -> Result<Image, Stage> {
        let c = cx.config();
        if bytes.len() > c.max_file_bytes {
            return Err(Stage::Validate);
        }
        let limits = png::Limits {
            bytes: c.max_decoded_bytes,
        };
        let mut decoder = png::Decoder::new_with_limits(Cursor::new(bytes), limits);
        decoder.set_transformations(png::Transformations::EXPAND);
        let info = decoder.read_header_info().map_err(|_| Stage::Decode)?;
        let (w, h) = (info.width, info.height);
        if w > c.max_image_edge
            || h > c.max_image_edge
            || u64::from(w).saturating_mul(h.into()) > c.max_image_pixels
        {
            return Err(Stage::Validate);
        }
        let mut reader = decoder.read_info().map_err(|_| Stage::Decode)?;
        let len = reader
            .output_buffer_size()
            .filter(|n| *n <= c.max_decoded_bytes)
            .ok_or(Stage::Validate)?;
        let mut out = vec![0; len];
        let frame = reader.next_frame(&mut out).map_err(|_| Stage::Decode)?;
        reader.finish().map_err(|_| Stage::Decode)?;
        let color = match frame.color_type {
            png::ColorType::Grayscale => ColorType::Gray,
            png::ColorType::GrayscaleAlpha => ColorType::GrayAlpha,
            png::ColorType::Rgb => ColorType::Rgb,
            png::ColorType::Rgba => ColorType::Rgba,
            // EXPAND turns palettes into RGB or RGBA.
            png::ColorType::Indexed => return Err(Stage::Decode),
        };
        let depth = match frame.bit_depth {
            png::BitDepth::Sixteen => BitDepth::Sixteen,
            // EXPAND widens 1, 2 and 4 bits to 8.
            _ => BitDepth::Eight,
        };
        out.truncate(frame.buffer_size());
        Ok(Image {
            size: [w, h],
            color,
            depth,
            srgb: reader.info().srgb.is_some(),
            bytes: out,
        })
    }
}

/// Unparsed font data for the UI, which does its own parsing (DECISIONS #1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontBytes(pub Vec<u8>);

/// TrueType and OpenType files, recognized by their SFNT version tag.
#[derive(Clone, Copy, Debug, Default)]
pub struct Font;

fn sfnt(header: &[u8]) -> bool {
    [b"OTTO", b"\0\x01\0\0", b"true"]
        .iter()
        .any(|tag| header.starts_with(*tag))
}

impl Loader for Font {
    type Output = FontBytes;

    fn extensions(&self) -> &[&str] {
        &["ttf", "otf"]
    }

    fn sniff(&self, header: &[u8]) -> bool {
        sfnt(header)
    }

    fn decode(&self, bytes: &[u8], cx: &LoadCx<'_>) -> Result<FontBytes, Stage> {
        let c = cx.config();
        if bytes.len() > c.max_file_bytes.min(c.max_decoded_bytes) {
            return Err(Stage::Validate);
        }
        // The SFNT header is 12 bytes: the version tag and the table directory's size.
        if !sfnt(bytes) || bytes.len() < 12 {
            return Err(Stage::Decode);
        }
        Ok(FontBytes(bytes.to_vec()))
    }
}

/// One triangle-list primitive. Optional attributes are empty when absent, otherwise as long
/// as `positions`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshData {
    /// Positions.
    pub positions: Vec<[f32; 3]>,
    /// Normals.
    pub normals: Vec<[f32; 3]>,
    /// Tangents; `w` is the bitangent sign.
    pub tangents: Vec<[f32; 4]>,
    /// First texture coordinate set (`TEXCOORD_0`), normalized integers converted.
    pub uv: Vec<[f32; 2]>,
    /// First color set (`COLOR_0`) as linear RGBA.
    pub colors: Vec<[f32; 4]>,
    /// Four palette indices per vertex (JOINTS_0), paired with weights.
    pub joints: Vec<[u16; 4]>,
    /// Four linear weights per vertex (WEIGHTS_0).
    pub weights: Vec<[f32; 4]>,
    /// Triangle list, every index below `positions.len()`.
    pub indices: Vec<u32>,
    /// Index into [`GltfScene::materials`]; `None` for the default material.
    pub material: Option<usize>,
}

/// Texture references of a [`Material`], resolved to paths of [`GltfScene::images`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MaterialTextures {
    /// sRGB base color.
    pub base_color: Option<Path>,
    /// Linear metallic (blue) and roughness (green).
    pub metallic_roughness: Option<Path>,
    /// Tangent-space normal map.
    pub normal: Option<Path>,
    /// Ambient occlusion (red).
    pub occlusion: Option<Path>,
    /// sRGB emissive color.
    pub emissive: Option<Path>,
}

/// A metallic-roughness material.
#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    /// Linear base color factor.
    pub color: [f32; 4],
    /// Metallic factor.
    pub metallic: f32,
    /// Roughness factor.
    pub roughness: f32,
    /// Texture maps.
    pub textures: MaterialTextures,
}

/// A node of the scene tree.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// Optional label. References use node indices.
    pub name: Option<String>,
    /// Index into [`GltfScene::skins`] for this mesh instance.
    pub skin: Option<usize>,
    /// Local rest components, absent for an explicit matrix.
    pub trs: Option<Trs>,
    /// Local transform, column-major.
    pub matrix: [[f32; 4]; 4],
    /// Index into [`GltfScene::meshes`].
    pub mesh: Option<usize>,
    /// Indices into [`GltfScene::nodes`], in document order.
    pub children: Vec<usize>,
}

/// A glTF scene in document order. The node graph is a forest within `max_depth`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GltfScene {
    /// Joint palettes in document order.
    pub skins: Vec<Skin>,
    /// Local transform clips in document order.
    pub animations: Vec<Animation>,
    /// Meshes, each a list of primitives.
    pub meshes: Vec<Vec<MeshData>>,
    /// Materials.
    pub materials: Vec<Material>,
    /// Every node.
    pub nodes: Vec<Node>,
    /// Root nodes of the default scene, or of the first scene.
    pub roots: Vec<usize>,
    /// Images, to be requested as their own assets.
    pub images: Vec<Path>,
}

/// glTF 2.0, `.gltf` with external buffers and `.glb`: triangle meshes, the node
/// tree, metallic-roughness materials, skins and local TRS clips.
///
/// Rejected with [`Stage::Validate`]: required extensions, sparse accessors, data URIs,
/// images stored in buffer views, extra influence sets, morph tracks, non-triangle modes and attribute
/// types outside the supported subset.
#[derive(Clone, Copy, Debug, Default)]
pub struct Gltf;

/// Resolve a relative URI reference: percent-decoded, then validated as a virtual path.
fn uri(base: &Path, reference: &str) -> Result<Path, Stage> {
    if reference.len() > MAX_PATH_LEN {
        return Err(Stage::Validate);
    }
    let mut out = Vec::with_capacity(reference.len());
    let mut bytes = reference.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let hex = |b: Option<u8>| char::from(b.unwrap_or_default()).to_digit(16);
            let (hi, lo) = (hex(bytes.next()), hex(bytes.next()));
            let (hi, lo) = hi.zip(lo).ok_or(Stage::Validate)?;
            out.push(u8::try_from(hi << 4 | lo).map_err(|_| Stage::Validate)?);
        } else {
            out.push(b)
        }
    }
    base.sibling(std::str::from_utf8(&out).map_err(|_| Stage::Validate)?)
}

fn parse(bytes: &[u8], c: &ServerConfig) -> Result<gltf::Gltf, Stage> {
    if bytes.len() > c.max_file_bytes || bytes.len() > c.max_decoded_bytes {
        return Err(Stage::Validate);
    }
    let mut g = gltf::Gltf::from_slice_without_validation(bytes).map_err(|_| Stage::Decode)?;
    // gltf-json 1.4 indexes POSITION while validating its extrema.
    let root = g.document.into_json();
    // Checked before the crate's validation, which reports unknown extensions as malformed.
    if root.asset.version != "2.0" || !root.extensions_required.is_empty() {
        return Err(Stage::Validate);
    }
    for primitive in root.meshes.iter().flat_map(|m| &m.primitives) {
        if primitive
            .attributes
            .values()
            .any(|a| a.value() >= root.accessors.len())
        {
            return Err(Stage::Validate);
        }
    }
    animation::validate(&root)?;
    g.document = gltf::Document::from_json(root).map_err(|_| Stage::Decode)?;
    Ok(g)
}

impl Loader for Gltf {
    type Output = GltfScene;

    fn extensions(&self) -> &[&str] {
        &["gltf", "glb"]
    }

    fn sniff(&self, header: &[u8]) -> bool {
        header.starts_with(b"glTF")
    }

    fn dependencies(&self, bytes: &[u8], cx: &LoadCx<'_>) -> Result<Vec<Path>, Stage> {
        let c = cx.config();
        let g = parse(bytes, c)?;
        let mut names = vec![];
        let mut left = c.max_decoded_bytes;
        for buffer in g.buffers() {
            left = left.checked_sub(buffer.length()).ok_or(Stage::Validate)?;
            if let gltf::buffer::Source::Uri(s) = buffer.source() {
                if names.len() >= c.max_references {
                    return Err(Stage::Validate);
                }
                names.push(uri(cx.path(), s)?)
            }
        }
        Ok(names)
    }

    fn decode(&self, bytes: &[u8], cx: &LoadCx<'_>) -> Result<GltfScene, Stage> {
        use Stage::Validate as V;
        let c = cx.config();
        let g = parse(bytes, c)?;
        let mut external = cx.inputs().iter();
        let mut buffers = vec![];
        for buffer in g.buffers() {
            let data = match buffer.source() {
                gltf::buffer::Source::Bin => g.blob.as_ref(),
                gltf::buffer::Source::Uri(_) => external.next(),
            }
            .ok_or(V)?;
            buffers.push(data.get(..buffer.length()).ok_or(V)?);
        }
        for view in g.views() {
            if view.offset().checked_add(view.length()).ok_or(V)? > view.buffer().length() {
                return Err(V);
            }
        }
        for a in g.accessors() {
            let view = a.view().ok_or(V)?;
            let stride = view.stride().unwrap_or(a.size());
            if a.sparse().is_some()
                || stride < a.size()
                || stride > 252
                || a.count()
                    .checked_sub(1)
                    .and_then(|n| n.checked_mul(stride))
                    .and_then(|n| n.checked_add(a.offset()))
                    .and_then(|n| n.checked_add(a.size()))
                    .ok_or(V)?
                    > view.length()
            {
                return Err(V);
            }
        }
        let mut images = vec![];
        for image in g.images() {
            let gltf::image::Source::Uri { uri: reference, .. } = image.source() else {
                return Err(V);
            };
            if images.len() >= c.max_references {
                return Err(V);
            }
            images.push(uri(cx.path(), reference)?);
        }
        let image = |t: Option<gltf::texture::Texture<'_>>| -> Result<Option<Path>, Stage> {
            t.map(|t| images.get(t.source().index()).cloned().ok_or(V))
                .transpose()
        };
        let mut materials = vec![];
        for m in g.materials() {
            let pbr = m.pbr_metallic_roughness();
            materials.push(Material {
                color: pbr.base_color_factor(),
                metallic: pbr.metallic_factor(),
                roughness: pbr.roughness_factor(),
                textures: MaterialTextures {
                    base_color: image(pbr.base_color_texture().map(|x| x.texture()))?,
                    metallic_roughness: image(
                        pbr.metallic_roughness_texture().map(|x| x.texture()),
                    )?,
                    normal: image(m.normal_texture().map(|x| x.texture()))?,
                    occlusion: image(m.occlusion_texture().map(|x| x.texture()))?,
                    emissive: image(m.emissive_texture().map(|x| x.texture()))?,
                },
            })
        }
        let mut budget = c.max_decoded_bytes;
        animation::charge::<Node>(&mut budget, g.nodes().len())?;
        let nodes: Vec<_> = g
            .nodes()
            .map(|n| {
                Ok(Node {
                    name: animation::label(n.name(), &mut budget)?,
                    skin: n.skin().map(|s| s.index()),
                    trs: animation::rest(n.transform())?,
                    matrix: n.transform().matrix(),
                    mesh: n.mesh().map(|m| m.index()),
                    children: n.children().map(|x| x.index()).collect(),
                })
            })
            .collect::<Result<_, Stage>>()?;
        // A forest: one parent per node, then every chain to a root within max_depth, which
        // also rules out cycles.
        let mut parents = vec![None; nodes.len()];
        for (i, n) in nodes.iter().enumerate() {
            for &child in &n.children {
                if parents.get_mut(child).ok_or(V)?.replace(i).is_some() {
                    return Err(V);
                }
            }
        }
        for i in 0..nodes.len() {
            let mut cur = Some(i);
            let mut depth = c.max_depth.min(nodes.len());
            while let Some(j) = cur {
                depth = depth.checked_sub(1).ok_or(V)?;
                cur = *parents.get(j).ok_or(V)?
            }
        }
        let roots = g
            .default_scene()
            .or_else(|| g.scenes().next())
            .map(|s| s.nodes().map(|n| n.index()).collect())
            .unwrap_or_default();
        let (mut vertices, mut indices) = (c.max_vertices, c.max_indices);
        let skins = animation::skins(&g, &buffers, &parents, &mut budget)?;
        let animations = animation::clips(&g, &buffers, &mut budget)?;
        let mut meshes = vec![];
        for mesh in g.meshes() {
            let mut group = vec![];
            for p in mesh.primitives() {
                use gltf::{
                    Semantic::*,
                    accessor::{DataType::*, Dimensions::*},
                };
                if p.mode() != gltf::mesh::Mode::Triangles {
                    return Err(V);
                }
                let n = p.get(&Positions).ok_or(V)?.count();
                let k = p.indices().map_or(n, |a| a.count());
                vertices = vertices.checked_sub(n).ok_or(V)?;
                indices = indices.checked_sub(k).ok_or(V)?;
                // Worst case per vertex: position, normal, tangent, uv and color as f32.
                budget = budget
                    .checked_sub(n.checked_mul(64).ok_or(V)?)
                    .and_then(|x| x.checked_sub(k.checked_mul(4)?))
                    .ok_or(V)?;
                if !k.is_multiple_of(3)
                    || p.indices().is_some_and(|a| {
                        a.dimensions() != Scalar || !matches!(a.data_type(), U8 | U16 | U32)
                    })
                {
                    return Err(V);
                }
                for (s, a) in p.attributes() {
                    if a.count() != n
                        || matches!(s, Joints(_) | Weights(_))
                            && a.normalized() != (matches!(s, Weights(_)) && a.data_type() != F32)
                        || !matches!(
                            (s, a.dimensions(), a.data_type()),
                            (Positions | Normals, Vec3, F32)
                                | (Tangents, Vec4, F32)
                                | (Joints(0), Vec4, U8 | U16)
                                | (Weights(0), Vec4, U8 | U16 | F32)
                                | (TexCoords(_), Vec2, U8 | U16 | F32)
                                | (Colors(_), Vec3 | Vec4, U8 | U16 | F32)
                        )
                    {
                        return Err(V);
                    }
                }
                let influenced = p.get(&Joints(0)).is_some();
                if influenced != p.get(&Weights(0)).is_some() {
                    return Err(V);
                }
                if influenced {
                    for semantic in [Joints(0), Weights(0)] {
                        let a = p.get(&semantic).ok_or(V)?;
                        let view = a.view().ok_or(V)?;
                        if !a.offset().is_multiple_of(4)
                            || !view.offset().is_multiple_of(a.data_type().size())
                            || view.stride().is_some_and(|s| !s.is_multiple_of(4))
                        {
                            return Err(V);
                        }
                    }
                    animation::charge::<([u16; 4], [f32; 4])>(&mut budget, n)?;
                }
                let r = p.reader(|x| buffers.get(x.index()).copied());
                let list: Vec<u32> = match r.read_indices() {
                    Some(i) => i.into_u32().collect(),
                    None => (0..u32::try_from(n).map_err(|_| V)?).collect(),
                };
                if list.iter().any(|&i| i as usize >= n) {
                    return Err(V);
                }
                let data = MeshData {
                    joints: r
                        .read_joints(0)
                        .into_iter()
                        .flat_map(|x| x.into_u16())
                        .collect(),
                    weights: r
                        .read_weights(0)
                        .into_iter()
                        .flat_map(|x| x.into_f32())
                        .collect(),
                    positions: r.read_positions().ok_or(V)?.collect(),
                    normals: r.read_normals().into_iter().flatten().collect(),
                    tangents: r.read_tangents().into_iter().flatten().collect(),
                    uv: r
                        .read_tex_coords(0)
                        .into_iter()
                        .flat_map(|x| x.into_f32())
                        .collect(),
                    colors: r
                        .read_colors(0)
                        .into_iter()
                        .flat_map(|x| x.into_rgba_f32())
                        .collect(),
                    indices: list,
                    material: p.material().index(),
                };
                if !data
                    .positions
                    .iter()
                    .chain(&data.normals)
                    .flatten()
                    .chain(data.colors.iter().chain(&data.tangents).flatten())
                    .chain(data.uv.iter().flatten())
                    .all(|v| v.is_finite())
                {
                    return Err(V);
                }
                if data.weights.iter().any(|w| {
                    !w.iter().all(|v| (0.0..=1.0).contains(v))
                        || (w.iter().sum::<f32>() - 1.0).abs() > 0.0001
                }) {
                    return Err(V);
                }
                group.push(data)
            }
            meshes.push(group)
        }
        animation::bindings(&nodes, &skins, &meshes)?;
        Ok(GltfScene {
            skins,
            animations,
            meshes,
            materials,
            nodes,
            roots,
            images,
        })
    }
}
