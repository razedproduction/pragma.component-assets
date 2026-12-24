//! Time and memory of `build_lods` at about 5,000, 50,000 and 500,000 triangles.
//!
//! `cargo run --release -p pragma_assets_mesh --example lod_bench`
//!
//! Each case runs in a process of its own, so that on Linux the peak of the resident memory
//! (`VmHWM`) belongs to it. Time is the median of five runs (three for the largest).
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]
#[path = "support/models/mod.rs"]
#[allow(dead_code)]
mod models;

use pragma_assets_mesh::{LodSettings, MeshLimits, Part, PartRef, build_lods};
use std::{error::Error, process::Command, time::Instant};

/// Peak resident memory in KiB, where the system tells.
fn peak() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
    line.split_whitespace().nth(1)?.parse().ok()
}

fn case(name: &str, runs: usize) -> Result<(), Box<dyn Error>> {
    let (kind, size) = name.split_once('-').ok_or("kind-size")?;
    let size: u32 = size.parse()?;
    // A sphere has size squared triangles, the arm four times size squared.
    let part = match kind {
        "sphere" => models::generated::globe(size),
        "skinned" => models::generated::arm(size, size * 2),
        _ => return Err("sphere or skinned".into()),
    };
    let refs: [PartRef<'_>; 1] = [Part::as_ref(&part)];
    let before = peak();
    let mut times = vec![];
    let mut levels = vec![];
    for _ in 0..runs {
        let start = Instant::now();
        let settings = LodSettings::default();
        let chain = build_lods(&refs, &settings, &MeshLimits::default(), &|| false)?;
        times.push(start.elapsed());
        levels = chain.levels.iter().map(|l| l.triangles).collect();
    }
    times.sort_unstable();
    let memory = peak().zip(before).map(|(a, b)| a.saturating_sub(b) / 1024);
    println!(
        "{kind:8} {:7} triangles  {:8.1} ms  {:>5} MiB  {levels:?}",
        part.indices.len() / 3,
        times[times.len() / 2].as_secs_f64() * 1e3,
        memory.map_or("?".into(), |m| m.to_string()),
    );
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    if let Some(name) = std::env::args().nth(1) {
        return case(&name, if name.len() > 10 { 3 } else { 5 });
    }
    let this = std::env::current_exe()?;
    for name in [
        "sphere-71",
        "sphere-224",
        "sphere-707",
        "skinned-35",
        "skinned-112",
        "skinned-354",
    ] {
        let status = Command::new(&this).arg(name).status()?;
        if !status.success() {
            return Err(format!("{name} failed").into());
        }
    }
    Ok(())
}
