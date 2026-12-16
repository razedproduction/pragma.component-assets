//! Editor asset facade.
//! ```
//! use pragma_assets::Path;
//! assert_eq!(Path::new("/a//b").unwrap().name(),"/a/b");
//! ```
#![forbid(unsafe_code)]
pub use pragma_assets_core::*;
pub use pragma_assets_formats::*;
pub use pragma_assets_server::*;
pub use pragma_assets_vfs::*;
/// Register the editor formats.
pub fn builtins(server: &mut AssetServer) {
    server.register(Png);
    server.register(Font);
    server.register(Gltf)
}
/// Schedule independent texture loads in document order.
pub fn textures(
    server: &mut AssetServer,
    scene: &GltfScene,
) -> Result<Vec<Handle<Image>>, AssetError> {
    scene.images.iter().map(|p| server.load(p.name())).collect()
}
