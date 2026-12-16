//! Shared asset contracts.
#![forbid(unsafe_code)]
use std::{any::Any, sync::Arc};
/// Canonical virtual name.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Path(String);
impl Path {
    /// Parse an absolute virtual name.
    pub fn new(s: &str) -> Result<Self, Stage> {
        if !s.starts_with('/') || s.starts_with("//") || s.len() > 4096 {
            return Err(Stage::Validate);
        }
        let mut out = String::new();
        for part in s.split('/').filter(|p| !matches!(*p, "" | ".")) {
            let base = part
                .split('.')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_uppercase();
            if part.ends_with(['.', ' '])
                || part.contains(['\\', ':', '?', '*', '"', '<', '>', '|', '#', '%'])
                || part.chars().any(char::is_control)
                || matches!(
                    base.as_str(),
                    "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
                )
                || ((base.starts_with("COM") || base.starts_with("LPT"))
                    && base.chars().count() == 4)
            {
                return Err(Stage::Validate);
            }
            out.push('/');
            out.push_str(part);
        }
        if out.is_empty() {
            out.push('/')
        }
        Ok(Self(out))
    }
    /// Borrow the normalized path.
    pub fn name(&self) -> &str {
        &self.0
    }
    /// Resolve a relative sibling.
    pub fn sibling(&self, s: &str) -> Result<Self, Stage> {
        if s.is_empty() || s.starts_with('/') || s.len() > 4096 {
            return Err(Stage::Validate);
        }
        Self::new(&format!(
            "{}/{s}",
            self.0.rsplit_once('/').ok_or(Stage::Validate)?.0
        ))
    }
}
/// Failure phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Stage {
    /// Source unavailable.
    Read,
    /// Malformed encoding.
    Decode,
    /// Invalid path, schema or resource budget.
    Validate,
    /// Executor or queue unavailable.
    Busy,
}
/// Failed operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetError(pub String, pub Stage);
/// Per-request ceilings.
#[derive(Clone, Copy, Debug)]
pub struct ServerConfig {
    /// Source bytes.
    pub file: usize,
    /// Total decoded bytes.
    pub bytes: usize,
    /// Image edge.
    pub edge: u32,
    /// Pixel count.
    pub pixels: u64,
    /// Vertex count.
    pub vertices: usize,
    /// Index count.
    pub indices: usize,
    /// Tree depth.
    pub depth: usize,
    /// Dependency count.
    pub references: usize,
    /// Retained slots and pending requests.
    pub capacity: usize,
    /// Watch period.
    pub interval: std::time::Duration,
}
impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            file: 32 << 20,
            bytes: 128 << 20,
            edge: 8192,
            pixels: 16777216,
            vertices: 1000000,
            indices: 3000000,
            depth: 64,
            references: 64,
            capacity: 1024,
            interval: std::time::Duration::from_millis(100),
        }
    }
}
/// Immutable decoded value.
pub type Value = Arc<dyn Any + Send + Sync>;
/// Inputs available on the CPU pool.
#[derive(Debug)]
pub struct LoadCx<'a>(pub &'a Path, pub &'a ServerConfig, pub &'a [Vec<u8>]);
/// Synchronous CPU stages separated by asynchronous dependency reads.
pub trait Loader: Send + Sync + 'static {
    /// Output type.
    type Output: Any + Send + Sync;
    /// Match extension or header.
    fn accepts(&self, ext: &str, header: &[u8]) -> bool;
    /// Required direct inputs in document order.
    fn dependencies(&self, _: &[u8], _: &LoadCx<'_>) -> Result<Vec<Path>, Stage> {
        Ok(vec![])
    }
    /// Construct a validated candidate.
    fn decode(&self, data: &[u8], cx: &LoadCx<'_>) -> Result<Self::Output, Stage>;
}
#[cfg(test)]
mod tests {
    use super::*;
    proptest::proptest! {
    #[test] fn traversal(parts in proptest::collection::vec("(abc|xyz|\\.\\.|\\.|)",1..12)){
    let s=format!("/{}",parts.join("/"));
    assert_eq!(Path::new(&s).is_ok(),!s.starts_with("//")&&!parts.iter().any(|p|p==".."));
    }}
}
