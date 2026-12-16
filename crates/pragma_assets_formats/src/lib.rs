//! Renderer-independent editor formats.
#![forbid(unsafe_code)]
use Stage::{Decode as D, Validate as V};
use pragma_assets_core::*;
use std::io::Cursor;
/// Expanded PNG, network byte order for 16-bit samples.
#[derive(Debug)]
pub struct Image {
    /// Pixel dimensions.
    pub size: [u32; 2],
    /// Channel layout.
    pub color: png::ColorType,
    /// Sample precision.
    pub depth: png::BitDepth,
    /// Explicit sRGB chunk.
    pub srgb: bool,
    /// Packed scanlines.
    pub bytes: Vec<u8>,
}
/// PNG loader.
#[derive(Debug)]
pub struct Png;
impl Loader for Png {
    type Output = Image;
    fn accepts(&self, e: &str, b: &[u8]) -> bool {
        e == "png" || b.starts_with(b"\x89PNG")
    }
    fn decode(&self, b: &[u8], cx: &LoadCx<'_>) -> Result<Image, Stage> {
        let c = cx.1;
        if b.len() > c.file {
            return Err(V);
        }
        let mut d = png::Decoder::new_with_limits(Cursor::new(b), png::Limits { bytes: c.bytes });
        d.set_transformations(png::Transformations::EXPAND);
        let info = d.read_header_info().map_err(|_| D)?;
        let (w, h) = (info.width, info.height);
        if w > c.edge || h > c.edge || u64::from(w).saturating_mul(h.into()) > c.pixels {
            return Err(V);
        }
        let mut r = d.read_info().map_err(|_| D)?;
        let n = r.output_buffer_size().filter(|n| *n <= c.bytes).ok_or(V)?;
        let mut bytes = vec![0; n];
        let frame = r.next_frame(&mut bytes).map_err(|_| D)?;
        r.finish().map_err(|_| D)?;
        Ok(Image {
            size: [w, h],
            color: frame.color_type,
            depth: frame.bit_depth,
            srgb: r.info().srgb.is_some(),
            bytes,
        })
    }
}
/// Unparsed font data for the UI.
#[derive(Debug)]
pub struct FontBytes(pub Vec<u8>);
/// SFNT loader.
#[derive(Debug)]
pub struct Font;
impl Loader for Font {
    type Output = FontBytes;
    fn accepts(&self, e: &str, b: &[u8]) -> bool {
        matches!(e, "ttf" | "otf") || sfnt(b)
    }
    fn decode(&self, b: &[u8], cx: &LoadCx<'_>) -> Result<FontBytes, Stage> {
        if b.len() > cx.1.file.min(cx.1.bytes) {
            return Err(V);
        }
        if !sfnt(b) || b.len() < 12 {
            return Err(D);
        }
        Ok(FontBytes(b.to_vec()))
    }
}
fn sfnt(b: &[u8]) -> bool {
    b.starts_with(b"OTTO") || b.starts_with(&[0, 1, 0, 0])
}
/// Triangle primitive.
#[derive(Debug)]
pub struct MeshData {
    /// XYZ.
    pub positions: Vec<[f32; 3]>,
    /// Optional normals.
    pub normals: Vec<[f32; 3]>,
    /// Tangents with handedness.
    pub tangents: Vec<[f32; 4]>,
    /// First UV set.
    pub uv: Vec<[f32; 2]>,
    /// First RGBA set.
    pub colors: Vec<[f32; 4]>,
    /// Triangle list.
    pub indices: Vec<u32>,
    /// Material index.
    pub material: Option<usize>,
}
/// Metallic roughness workflow.
#[derive(Debug)]
pub struct Material {
    /// Linear base color.
    pub color: [f32; 4],
    /// Metallic factor.
    pub metallic: f32,
    /// Roughness factor.
    pub roughness: f32,
    /// Base color, metallic-roughness, normal, occlusion and emissive maps.
    pub textures: [Option<Path>; 5],
}
/// Local scene node.
#[derive(Debug)]
pub struct Node {
    /// Column-major transform.
    pub matrix: [[f32; 4]; 4],
    /// Mesh group.
    pub mesh: Option<usize>,
    /// Ordered child indices.
    pub children: Vec<usize>,
}
/// Scene in document order.
#[derive(Debug)]
pub struct GltfScene {
    /// Mesh groups.
    pub meshes: Vec<Vec<MeshData>>,
    /// Surface definitions.
    pub materials: Vec<Material>,
    /// Tree storage.
    pub nodes: Vec<Node>,
    /// Default scene roots.
    pub roots: Vec<usize>,
    /// Independent image requests.
    pub images: Vec<Path>,
}
/// Static glTF 2.0 triangles.
#[derive(Debug)]
pub struct Gltf;
fn parse(b: &[u8], c: &ServerConfig) -> Result<gltf::Gltf, Stage> {
    if b.len() > c.file || b.len() > c.bytes {
        return Err(V);
    }
    let mut g = gltf::Gltf::from_slice_without_validation(b).map_err(|_| D)?;
    // gltf-json 1.4 indexes POSITION while validating its extrema.
    let root = g.document.into_json();
    for primitive in root.meshes.iter().flat_map(|m| &m.primitives) {
        if primitive
            .attributes
            .values()
            .any(|a| a.value() >= root.accessors.len())
        {
            return Err(V);
        }
    }
    g.document = gltf::Document::from_json(root).map_err(|_| D)?;
    if g.as_json().asset.version != "2.0" || g.extensions_required().next().is_some() {
        return Err(V);
    }
    Ok(g)
}
impl Loader for Gltf {
    type Output = GltfScene;
    fn accepts(&self, e: &str, b: &[u8]) -> bool {
        matches!(e, "gltf" | "glb") || b.starts_with(b"glTF")
    }
    fn dependencies(&self, b: &[u8], cx: &LoadCx<'_>) -> Result<Vec<Path>, Stage> {
        let g = parse(b, cx.1)?;
        let mut names = vec![];
        let mut left = cx.1.bytes;
        for buf in g.buffers() {
            left = left.checked_sub(buf.length()).ok_or(V)?;
            if let gltf::buffer::Source::Uri(s) = buf.source() {
                if names.len() >= cx.1.references {
                    return Err(V);
                }
                names.push(cx.0.sibling(s)?)
            }
        }
        Ok(names)
    }
    fn decode(&self, b: &[u8], cx: &LoadCx<'_>) -> Result<GltfScene, Stage> {
        let c = cx.1;
        let g = parse(b, c)?;
        let mut ext = cx.2.iter();
        let mut buffers = vec![];
        for buf in g.buffers() {
            let bytes = match buf.source() {
                gltf::buffer::Source::Bin => g.blob.as_ref(),
                _ => ext.next(),
            }
            .ok_or(V)?;
            buffers.push(bytes.get(..buf.length()).ok_or(V)?);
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
            let gltf::image::Source::Uri { uri, .. } = image.source() else {
                return Err(V);
            };
            if images.len() >= c.references {
                return Err(V);
            }
            images.push(cx.0.sibling(uri)?);
        }
        let mut materials = vec![];
        for m in g.materials() {
            let p = m.pbr_metallic_roughness();
            let mut textures: [Option<Path>; 5] = Default::default();
            for (slot, t) in textures.iter_mut().zip([
                p.base_color_texture().map(|x| x.texture()),
                p.metallic_roughness_texture().map(|x| x.texture()),
                m.normal_texture().map(|x| x.texture()),
                m.occlusion_texture().map(|x| x.texture()),
                m.emissive_texture().map(|x| x.texture()),
            ]) {
                if let Some(t) = t {
                    *slot = Some(images.get(t.source().index()).ok_or(V)?.clone())
                }
            }
            materials.push(Material {
                color: p.base_color_factor(),
                metallic: p.metallic_factor(),
                roughness: p.roughness_factor(),
                textures,
            })
        }
        let nodes: Vec<_> = g
            .nodes()
            .map(|n| Node {
                matrix: n.transform().matrix(),
                mesh: n.mesh().map(|m| m.index()),
                children: n.children().map(|x| x.index()).collect(),
            })
            .collect();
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
            let mut depth = c.depth.min(nodes.len());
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
        let (mut vertices, mut indices, mut bytes) = (c.vertices, c.indices, c.bytes);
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
                bytes = bytes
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
                        || !matches!(
                            (s, a.dimensions(), a.data_type()),
                            (Positions | Normals, Vec3, F32)
                                | (Tangents, Vec4, F32)
                                | (TexCoords(_), Vec2, U8 | U16 | F32)
                                | (Colors(_), Vec3 | Vec4, U8 | U16 | F32)
                        )
                    {
                        return Err(V);
                    }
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
                group.push(data)
            }
            meshes.push(group)
        }
        Ok(GltfScene {
            images,
            materials,
            meshes,
            nodes,
            roots,
        })
    }
}
