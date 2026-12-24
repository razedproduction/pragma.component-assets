//! Writes every level of the test models as OBJ, and pictures that compare them with the original.
//!
//! `cargo run --release -p pragma_assets_mesh --example lod_images -- [directory] [model]`
//!
//! For each model there are two pictures, drawn on the CPU. `NAME_large.png` has the original and
//! all levels at one large size with their edges. `NAME_sizes.png` has a row for each level at the
//! size in pixels where it begins: the original, the level, and the difference four times as
//! strong, then the same enlarged. A table with the numbers goes to the console.
#![allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]
#[path = "support/draw.rs"]
mod draw;
#[path = "support/models/mod.rs"]
#[allow(dead_code)]
mod models;

use draw::Picture;
use models::measure::{farthest, triangles};
use pragma_assets_mesh::{LodSettings, MeshLimits, Part, PartRef, build_lods, lod_sizes};
use std::{error::Error, fmt::Write, path::PathBuf, time::Instant};

fn obj(parts: &[Part]) -> Result<String, std::fmt::Error> {
    let mut out = String::new();
    let mut first = 1;
    for (i, part) in parts.iter().enumerate() {
        writeln!(out, "g part{i}")?;
        for [x, y, z] in &part.positions {
            writeln!(out, "v {x} {y} {z}")?;
        }
        for n in 0..part.positions.len() {
            let [u, v] = part.uv.get(n).copied().unwrap_or_default();
            let [x, y, z] = part.normals.get(n).copied().unwrap_or_default();
            writeln!(out, "vt {u} {}\nvn {x} {y} {z}", 1.0 - v)?;
        }
        for t in part.indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| i + first);
            writeln!(out, "f {a}/{a}/{a} {b}/{b}/{b} {c}/{c}/{c}")?;
        }
        first += u32::try_from(part.positions.len()).unwrap_or(0);
    }
    Ok(out)
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = std::env::args().skip(1);
    let directory = PathBuf::from(arguments.next().unwrap_or("target/lods".into()));
    let only = arguments.next();
    std::fs::create_dir_all(&directory)?;
    println!(
        "model    level triangles vertices   error  to level  to orig.  below px  mean diff  max diff"
    );
    for (name, parts) in models::all() {
        if only.as_ref().is_some_and(|o| o != name) {
            continue;
        }
        let refs: Vec<PartRef<'_>> = parts.iter().map(Part::as_ref).collect();
        let start = Instant::now();
        let settings = LodSettings::default();
        let chain = build_lods(&refs, &settings, &MeshLimits::default(), &|| false)?;
        let took = start.elapsed();
        let sizes = lod_sizes(&chain.errors(), chain.radius, 1.0).ok_or("no sizes")?;
        std::fs::write(directory.join(format!("{name}_0.obj")), obj(&parts)?)?;
        let original = triangles(&parts);
        let view = draw::View::new(&parts, chain.radius);

        let large = 420;
        let mut sheet = Picture::new(large * (chain.levels.len() + 1), large);
        sheet.paste(
            &view.draw(&parts, large, large as f32 * 0.95, true),
            0,
            0,
            1,
        );
        let rows: Vec<usize> = sizes
            .iter()
            .map(|s| (*s as usize).clamp(16, 420) + 8)
            .collect();
        let mut compare = Picture::new(3 * 428 + 3 * 264, rows.iter().map(|r| r.max(&264)).sum());
        let mut y = 0;
        for (i, ((level, size), side)) in chain.levels.iter().zip(&sizes).zip(&rows).enumerate() {
            std::fs::write(
                directory.join(format!("{name}_{}.obj", i + 1)),
                obj(&level.parts)?,
            )?;
            let picture = view.draw(&level.parts, large, large as f32 * 0.95, true);
            sheet.paste(&picture, large * (i + 1), 0, 1);

            let shown = size.min(420.0);
            let (a, b) = (
                view.draw(&parts, *side, shown, false),
                view.draw(&level.parts, *side, shown, false),
            );
            let (difference, mean, max) = a.difference(&b, 4);
            let zoom = (256 / side).max(1);
            for (column, picture) in [&a, &b, &difference].into_iter().enumerate() {
                compare.paste(picture, column * 428, y, 1);
                if *side <= 256 {
                    compare.paste(picture, 3 * 428 + column * 264, y, zoom);
                }
            }
            y += side.max(&264);
            let there = triangles(&level.parts);
            println!(
                "{name:8} {:5} {:9} {:8} {:.5}   {:.5}   {:.5}  {size:8.1}  {mean:9.2}  {max:8}",
                i + 1,
                level.triangles,
                level.parts.iter().map(|p| p.positions.len()).sum::<usize>(),
                level.error,
                farthest(&original, &there, 40_000),
                farthest(&there, &original, 40_000),
            );
        }
        println!(
            "{name}: {} triangles, {:?} in {took:.1?}",
            chain.triangles, chain.stop
        );
        sheet.save(&directory.join(format!("{name}_large.png")))?;
        compare.save(&directory.join(format!("{name}_sizes.png")))?;
    }
    println!("in {}", directory.display());
    Ok(())
}
