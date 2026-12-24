//! What every level must be, on real and generated models and on random closed ones.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::panic
)]
#[path = "../examples/support/models/mod.rs"]
#[allow(dead_code)]
mod models;

use models::measure::{farthest, triangles};
use models::{Vec3, generated, suzanne, teapot::teapot};
use pragma_assets_mesh::*;
use proptest::prelude::*;
use std::collections::{HashMap, HashSet};

fn build(parts: &[Part], settings: LodSettings) -> LodChain {
    let refs: Vec<_> = parts.iter().map(Part::as_ref).collect();
    build_lods(&refs, &settings, &MeshLimits::default(), &|| false).unwrap()
}

/// Bits that are equal for equal numbers.
fn bits<const N: usize>(v: [f32; N]) -> [u32; N] {
    v.map(|x| (x + 0.0).to_bits())
}

/// How often each directed edge appears, by place, over all parts, without triangles that have
/// two corners in one place.
fn edges(parts: &[Part]) -> HashMap<[[u32; 3]; 2], usize> {
    let mut out = HashMap::new();
    for part in parts {
        for t in part.indices.as_chunks::<3>().0 {
            let p = t.map(|i| bits(part.positions[i as usize]));
            if p[0] != p[1] && p[1] != p[2] && p[2] != p[0] {
                for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                    *out.entry([p[a], p[b]]).or_insert(0) += 1;
                }
            }
        }
    }
    out
}

fn open_edges(parts: &[Part]) -> usize {
    let edges = edges(parts);
    let open = |(edge, _): &(&[[u32; 3]; 2], &usize)| !edges.contains_key(&[edge[1], edge[0]]);
    edges.iter().filter(open).count()
}

fn is_closed_manifold(parts: &[Part]) -> bool {
    open_edges(parts) == 0 && edges(parts).values().all(|n| *n == 1)
}

fn bounds(parts: &[Part]) -> [[f32; 3]; 2] {
    let mut out = [[f32::MAX; 3], [f32::MIN; 3]];
    for p in parts.iter().flat_map(|p| &p.positions) {
        for i in 0..3 {
            out[0][i] = out[0][i].min(p[i]);
            out[1][i] = out[1][i].max(p[i]);
        }
    }
    out
}

/// Triangles without an area, and those that face away from the normals of their corners.
fn bad_triangles(parts: &[Part]) -> (usize, usize) {
    let (mut flat, mut turned) = (0, 0);
    for part in parts {
        for t in part.indices.as_chunks::<3>().0 {
            let [a, b, c] = t.map(|i| Vec3::from_array(part.positions[i as usize]));
            let face = (b - a).cross(c - a);
            flat += usize::from(face.length() <= 0.0);
            if !part.normals.is_empty() {
                let n = t.map(|i| Vec3::from_array(part.normals[i as usize]));
                turned += usize::from(face.dot(n[0] + n[1] + n[2]) <= 0.0);
            }
        }
    }
    (flat, turned)
}

type Place = ([u32; 3], Option<([u16; 4], [u32; 4])>);
type Looks = (
    Option<[u32; 3]>,
    Option<[u32; 4]>,
    Option<[u32; 2]>,
    Option<[u32; 4]>,
);

fn place(part: &Part, i: usize) -> Place {
    let skin = part.joints.get(i).zip(part.weights.get(i));
    (bits(part.positions[i]), skin.map(|(j, w)| (*j, bits(*w))))
}

fn looks(part: &Part, i: usize) -> Looks {
    (
        part.normals.get(i).map(|v| bits(*v)),
        part.tangents.get(i).map(|v| bits(*v)),
        part.uv.get(i).map(|v| bits(*v)),
        part.colors.get(i).map(|v| bits(*v)),
    )
}

/// Everything that is promised for any valid input whose triangles are sound.
fn check(name: &str, parts: &[Part], chain: &LodChain) {
    let closed = is_closed_manifold(parts);
    let [lo, hi] = bounds(parts);
    let (mut triangles, mut error) = (chain.triangles, 0.0);
    let mut before = parts.to_vec();
    for (i, level) in chain.levels.iter().enumerate() {
        let name = format!("{name}, level {}", i + 1);
        assert!(level.triangles < triangles, "{name}: not fewer triangles");
        assert!(level.error >= error && level.error.is_finite(), "{name}");
        (triangles, error) = (level.triangles, level.error);
        assert_eq!(level.parts.len(), parts.len());
        let sum: usize = level.parts.iter().map(|p| p.indices.len() / 3).sum();
        assert_eq!(sum, level.triangles);

        for ((part, original), finer) in level.parts.iter().zip(parts).zip(&before) {
            let n = part.positions.len();
            assert!(original.indices.is_empty() == part.indices.is_empty());
            assert!(part.indices.iter().all(|i| (*i as usize) < n), "{name}");
            let used: HashSet<_> = part.indices.iter().collect();
            assert_eq!(used.len(), n, "{name}: vertices without use");
            for (len, given) in [
                (part.normals.len(), original.normals.len()),
                (part.tangents.len(), original.tangents.len()),
                (part.uv.len(), original.uv.len()),
                (part.colors.len(), original.colors.len()),
                (part.joints.len(), original.joints.len()),
                (part.weights.len(), original.weights.len()),
            ] {
                assert_eq!(len, if given == 0 { 0 } else { n }, "{name}");
            }
            // Nothing is invented: so tangents stay of one hand and weights stay sums of one.
            let count = original.positions.len();
            let places: HashSet<_> = (0..count).map(|i| place(original, i)).collect();
            let all: HashSet<_> = (0..count).map(|i| looks(original, i)).collect();
            assert!((0..n).all(|i| places.contains(&place(part, i))), "{name}");
            assert!((0..n).all(|i| all.contains(&looks(part, i))), "{name}");
            if i > 0 && part.indices.len() == finer.indices.len() {
                assert_eq!(part, finer, "{name}: changed without losing a triangle");
            }
        }
        // One place, one skin: a pose opens no cracks.
        let mut skins = HashMap::new();
        for part in &level.parts {
            for i in 0..part.positions.len() {
                let (place, skin) = place(part, i);
                assert_eq!(*skins.entry(place).or_insert(skin), skin, "{name}: crack");
            }
        }
        if closed {
            assert!(is_closed_manifold(&level.parts), "{name}: not closed");
        }
        assert!(open_edges(&level.parts) <= open_edges(parts), "{name}");
        assert_eq!(bad_triangles(&level.parts), (0, 0), "{name}: flat, turned");
        let [l, h] = bounds(&level.parts);
        for k in 0..3 {
            assert!(l[k] >= lo[k] && h[k] <= hi[k], "{name}: outside");
            assert!(l[k] - lo[k] <= level.error * 1.05 && hi[k] - h[k] <= level.error * 1.05);
        }
        before = level.parts.clone();
    }
}

fn small_models() -> Vec<(&'static str, Vec<Part>)> {
    vec![
        ("teapot", vec![teapot(6)]),
        ("suzanne", vec![suzanne()]),
        ("globe", vec![generated::globe(48)]),
        ("crate", vec![generated::rounded_crate(8)]),
        ("arm", vec![generated::arm(24, 48)]),
        ("ball", generated::two_materials(48)),
        ("terrain", vec![generated::terrain(32)]),
    ]
}

#[test]
fn models_keep_every_promise() {
    for (name, parts) in small_models() {
        let chain = build(&parts, LodSettings::default());
        assert!(chain.levels.len() >= 2, "{name}: {:?}", chain.stop);
        check(name, &parts, &chain);
        let sizes = lod_sizes(&chain.errors(), chain.radius, 1.0).unwrap();
        assert!(sizes.windows(2).all(|p| p[1] < p[0]));
        assert!(sizes.last().unwrap() >= &19.9, "max_error of 0.05");
        // A quarter as long as the shape allows it.
        assert!(chain.levels[0].triangles * 4 <= chain.triangles, "{name}");
    }
}

/// The estimate against points spread over both surfaces, measured without the library.
#[test]
fn error_against_a_measured_distance() {
    let mut worst = 0.0f32;
    for (name, parts) in small_models() {
        let chain = build(&parts, LodSettings::default());
        let original = triangles(&parts);
        for (i, level) in chain.levels.iter().enumerate() {
            let there = triangles(&level.parts);
            let to = farthest(&original, &there, 4_000);
            let back = farthest(&there, &original, 4_000);
            // Distances of 0 come out as rounding errors.
            let measured = to.max(back) - 1e-5 * chain.radius;
            let ratio = measured / level.error;
            println!(
                "{name} {}: {:.5}, {to:.5} there, {back:.5} back",
                i + 1,
                level.error
            );
            worst = worst.max(ratio);
            assert!(ratio < 1.25, "{name}: {measured} is above {}", level.error);
        }
    }
    println!("measured is at most {worst:.3} times the estimate");
}

#[test]
fn equal_bytes_everywhere() {
    // FNV-1a over every byte of the levels. Both models are made without functions of the
    // platform's library, so this holds on Windows and Linux alike.
    let hash = |chain: &LodChain| {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut word = |w: u32| {
            for b in w.to_le_bytes() {
                hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }
        };
        for level in &chain.levels {
            word(level.error.to_bits());
            for part in &level.parts {
                part.positions
                    .iter()
                    .flatten()
                    .for_each(|x| word(x.to_bits()));
                part.normals
                    .iter()
                    .flatten()
                    .for_each(|x| word(x.to_bits()));
                part.uv.iter().flatten().for_each(|x| word(x.to_bits()));
                part.indices.iter().for_each(|i| word(*i));
            }
        }
        hash
    };
    // Changed on purpose? Then raise ALGORITHM_VERSION too.
    for (name, part, expected) in [
        ("teapot", teapot(6), TEAPOT_HASH),
        ("suzanne", suzanne(), SUZANNE_HASH),
    ] {
        let parts = [part];
        let first = build(&parts, LodSettings::default());
        assert_eq!(first, build(&parts, LodSettings::default()));
        assert_eq!(hash(&first), expected, "{name}: {:#x}", hash(&first));
        // On threads at the same time.
        std::thread::scope(|scope| {
            let run = || build(&parts, LodSettings::default());
            let all: Vec<_> = (0..4).map(|_| scope.spawn(run)).collect();
            for one in all {
                assert_eq!(one.join().unwrap(), first);
            }
        });
    }
}

const TEAPOT_HASH: u64 = 0xf858_4e30_81e5_bdf1;
const SUZANNE_HASH: u64 = 0xa982_4e33_2ed8_bb72;

#[test]
fn size_does_not_matter() {
    let parts = [suzanne()];
    let chain = build(&parts, LodSettings::default());
    // Powers of two are exact. The largest is near the end of f32.
    for power in [-60, 40, 125] {
        let s = 2.0f32.powi(power);
        let mut scaled = parts.clone();
        for p in &mut scaled[0].positions {
            *p = p.map(|x| x * s);
        }
        let other = build(&scaled, LodSettings::default());
        assert_eq!(other.levels.len(), chain.levels.len());
        for (a, b) in chain.levels.iter().zip(&other.levels) {
            assert_eq!(a.parts[0].indices, b.parts[0].indices, "{power}");
            assert_eq!(a.error * s, b.error, "{power}");
        }
    }
}

#[test]
fn settings_rule_the_chain() {
    let parts = [generated::globe(48)];
    let default = LodSettings::default();
    let one = build(
        &parts,
        LodSettings {
            levels: 1,
            ..default
        },
    );
    assert_eq!((one.levels.len(), one.stop), (1, Stop::Complete));
    let strict = LodSettings {
        max_error: 0.002,
        ..default
    };
    let strict = build(&parts, strict);
    assert_eq!(strict.stop, Stop::Error);
    let across = strict.radius * 2.0;
    assert!(strict.levels.iter().all(|l| l.error <= 0.002001 * across));
    let half = build(
        &parts,
        LodSettings {
            ratio: 0.5,
            ..default
        },
    );
    let first = &half.levels[0];
    assert!(first.triangles * 2 <= half.triangles && first.triangles * 5 > half.triangles * 2);

    let refs = [parts[0].as_ref()];
    let limits = MeshLimits::default();
    for bad in [
        LodSettings {
            levels: 0,
            ..default
        },
        LodSettings {
            levels: 8,
            ..default
        },
        LodSettings {
            ratio: 0.0,
            ..default
        },
        LodSettings {
            ratio: f32::NAN,
            ..default
        },
        LodSettings {
            max_error: 0.0,
            ..default
        },
        LodSettings {
            max_error: f32::INFINITY,
            ..default
        },
    ] {
        assert_eq!(
            build_lods(&refs, &bad, &limits, &|| false),
            Err(MeshError::Settings)
        );
    }
}

/// Colors and weights that change on a flat sheet, where the distance alone sees nothing.
#[test]
fn looks_count_on_a_flat_sheet() {
    let sheet = |paint: &dyn Fn(&mut Part, f32)| {
        let mut part = generated::terrain(24);
        part.colors.clear();
        for i in 0..part.positions.len() {
            part.positions[i][1] = 0.0;
            part.normals[i] = [0.0, 1.0, 0.0];
            let x = part.positions[i][0];
            paint(&mut part, x);
        }
        part
    };
    let plain = build(&[sheet(&|_, _| ())], LodSettings::default());
    assert!(plain.levels.last().unwrap().error < 1e-5);
    let half = |x: f32| if x < 0.3 { 1.0 } else { 0.0 };
    let colored = sheet(&|part, x| part.colors.push([half(x), 0.0, 0.0, 1.0]));
    let skinned = sheet(&|part, x| {
        part.joints.push([4, 9, 0, 0]);
        part.weights.push([half(x), 1.0 - half(x), 0.0, 0.0]);
    });
    for (name, part) in [("colored", colored), ("skinned", skinned)] {
        let parts = [part];
        let chain = build(&parts, LodSettings::default());
        check(name, &parts, &chain);
        for level in &chain.levels {
            // The mean difference to the paint of the original over the sheet.
            let part = &level.parts[0];
            let values: Vec<f32> = if part.colors.is_empty() {
                part.weights.iter().map(|w| w[0]).collect()
            } else {
                part.colors.iter().map(|c| c[0]).collect()
            };
            let (mut sum, mut area) = (0.0, 0.0);
            for t in part.indices.as_chunks::<3>().0 {
                let t = t.map(|i| i as usize);
                let [a, b, c] = t.map(|i| Vec3::from_array(part.positions[i]));
                let size = (b - a).cross(c - a).length();
                for k in 0..400 {
                    let (u, v) = (
                        (k % 20) as f32 / 20.0 + 0.025,
                        (k / 20) as f32 / 20.0 + 0.025,
                    );
                    if u + v < 1.0 {
                        let w = [1.0 - u - v, u, v];
                        let mix = |x: [f32; 3]| x[0] * w[0] + x[1] * w[1] + x[2] * w[2];
                        let x = mix([a.x, b.x, c.x]);
                        sum += (mix(t.map(|i| values[i])) - half(x)).abs() * size;
                        area += size;
                    }
                }
            }
            let mean = sum / area;
            println!("{name}: {} triangles, off by {mean:.3}", level.triangles);
            // A difference of 1 in color counts as 0.3 of the diagonal; weights count less here.
            let error = level.error / (2.0 * chain.radius);
            assert!(
                mean * 0.3 <= error * 2.0 + 0.006,
                "{name}: {mean} against {error}"
            );
        }
    }
}

/// Two halves with mirrored texture: normals and texture coordinates agree at the seam, only the
/// hand of the tangent space differs.
#[test]
fn mirrored_tangents_do_not_mix() {
    let mut part = Part::default();
    let n = 24u32;
    for side in [-1.0f32, 1.0] {
        let first = part.positions.len() as u32;
        for j in 0..=n {
            for i in 0..=n {
                let (u, v) = (i as f32 / n as f32, j as f32 / n as f32);
                part.positions.push([side * u, v, 0.1 * (u * u + v * v)]);
                part.normals.push([0.0, 0.0, 1.0]);
                part.uv.push([u, v]);
                part.tangents.push([side, 0.0, 0.0, side]);
            }
        }
        for j in 0..n {
            for i in 0..n {
                let a = first + j * (n + 1) + i;
                let (b, c, d) = (a + 1, a + n + 1, a + n + 2);
                let square = if side > 0.0 {
                    [a, b, d, a, d, c]
                } else {
                    [a, d, b, a, c, d]
                };
                part.indices.extend(square);
            }
        }
    }
    let parts = [part];
    let chain = build(&parts, LodSettings::default());
    check("mirrored", &parts, &chain);
    for level in &chain.levels {
        let part = &level.parts[0];
        for t in part.indices.as_chunks::<3>().0 {
            let hands = t.map(|i| part.tangents[i as usize][3]);
            assert!(hands[0] == hands[1] && hands[1] == hands[2]);
            let x: f32 = t.iter().map(|i| part.positions[*i as usize][0]).sum();
            assert_eq!(x.signum(), hands[0]);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 48,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Spheres and crates with random dents, as one part or cut in two at random.
    #[test]
    fn closed_meshes_stay_closed(
        around in 6u32..28,
        dents in prop::collection::vec((prop::array::uniform3(-1.0f32..1.0), 0.0f32..0.3), 0..6),
        cut in -1.0f32..1.0,
        two in any::<bool>(),
        normals in any::<bool>(),
    ) {
        let mut whole = generated::globe(around);
        let dent = |p: [f32; 3]| {
            let p = Vec3::from_array(p);
            let depth: f32 = dents.iter().map(|(at, depth)| {
                let d = p.distance(Vec3::from_array(*at));
                depth * (1.0 - d).max(0.0)
            }).sum();
            (p * (1.0 - depth.min(0.6))).to_array()
        };
        for p in &mut whole.positions {
            *p = dent(*p);
        }
        // The normals of the sphere do not fit any more.
        whole.normals.clear();
        whole.tangents.clear();
        if normals {
            let mut sums = HashMap::new();
            for t in whole.indices.as_chunks::<3>().0 {
                let [a, b, c] = t.map(|i| Vec3::from_array(whole.positions[i as usize]));
                for i in t {
                    let sum = sums.entry(bits(whole.positions[*i as usize])).or_insert(Vec3::ZERO);
                    *sum = *sum + (b - a).cross(c - a);
                }
            }
            whole.normals = whole.positions.iter().map(|p| {
                let sum = sums.get(&bits(*p)).copied().unwrap_or(Vec3::ZERO);
                if sum.length() > 0.0 { sum.normalize().to_array() } else { [0.0, 1.0, 0.0] }
            }).collect();
        }
        let mut parts = vec![whole.clone()];
        if two {
            let mut halves = vec![whole.clone(), whole.clone()];
            halves.iter_mut().for_each(|h| h.indices.clear());
            for t in whole.indices.as_chunks::<3>().0 {
                let y: f32 = t.iter().map(|i| whole.positions[*i as usize][1]).sum();
                halves[usize::from(y > cut)].indices.extend(t);
            }
            parts = halves;
        }
        prop_assume!(bad_triangles(&parts).1 == 0 || !normals);
        let chain = build(&parts, LodSettings { max_error: 0.2, ..Default::default() });
        check("dented", &parts, &chain);
    }
}
