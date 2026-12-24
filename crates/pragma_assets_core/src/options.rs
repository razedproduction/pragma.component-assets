//! Options of a request, and what a loader counts.

use std::{
    any::Any,
    collections::BTreeMap,
    fmt,
    sync::{Mutex, PoisonError},
};

/// How a file should be decoded, given with a request (DECISIONS #19).
///
/// Options are part of what an asset is: a path loaded with two different identities gives two
/// assets, each with its own version, reloads and [`ContentHash`](crate::ContentHash).
///
/// ```
/// use pragma_assets_core::{LoadCx, LoadOptions, Loader, Path, ServerConfig, Stage};
///
/// #[derive(Debug)]
/// struct Upper(bool);
/// impl LoadOptions for Upper {
///     fn identity(&self) -> Vec<u8> {
///         if self.0 { b"upper".to_vec() } else { vec![] }
///     }
/// }
///
/// struct Text;
/// impl Loader for Text {
///     type Output = String;
///     fn extensions(&self) -> &[&str] {
///         &["txt"]
///     }
///     fn accepts(&self, options: &dyn LoadOptions) -> bool {
///         (options as &dyn std::any::Any).is::<Upper>()
///     }
///     fn decode(&self, bytes: &[u8], cx: &LoadCx<'_>) -> Result<String, Stage> {
///         let text = String::from_utf8(bytes.to_vec()).map_err(|_| Stage::Decode)?;
///         let upper = cx.options::<Upper>().is_some_and(|u| u.0);
///         Ok(if upper { text.to_uppercase() } else { text })
///     }
/// }
///
/// let (path, config) = (Path::new("/notes.txt")?, ServerConfig::default());
/// let cx = LoadCx::new(&path, &config, &[]);
/// assert_eq!(Text.decode(b"hi", &cx)?, "hi");
/// assert_eq!(Text.decode(b"hi", &cx.with_options(&Upper(true)))?, "HI");
/// # Ok::<(), Stage>(())
/// ```
pub trait LoadOptions: Any + Send + Sync + fmt::Debug {
    /// Bytes that differ whenever the decoded asset may differ: a name, a version of the method
    /// and all values. Empty when the options ask for nothing, which is the same as none.
    fn identity(&self) -> Vec<u8>;
}

/// Numbers that a loader reports about its work, by name. They are no part of the asset, so
/// times may be among them.
///
/// ```
/// use pragma_assets_core::Counters;
///
/// let counters = Counters::default();
/// counters.add("pages", 2);
/// counters.add("pages", 1);
/// assert_eq!(counters.into_map().get("pages"), Some(&3));
/// ```
#[derive(Debug, Default)]
pub struct Counters(Mutex<BTreeMap<&'static str, u64>>);

impl Counters {
    /// Adds `n` to the counter `name`.
    pub fn add(&self, name: &'static str, n: u64) {
        let mut map = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let counter = map.entry(name).or_default();
        *counter = counter.saturating_add(n);
    }

    /// All counters.
    pub fn into_map(self) -> BTreeMap<&'static str, u64> {
        self.0.into_inner().unwrap_or_else(PoisonError::into_inner)
    }
}
