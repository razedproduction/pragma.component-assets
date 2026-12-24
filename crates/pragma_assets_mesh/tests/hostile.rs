//! Input from strangers: a typed error or sound levels, never a panic, and bounded work.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::panic
)]
use pragma_assets_mesh::*;
use proptest::prelude::*;
use std::cell::Cell;

fn try_build(parts: &[Part]) -> Result<LodChain, MeshError> {
    let refs: Vec<_> = parts.iter().map(Part::as_ref).collect();
    let settings = LodSettings::default();
    build_lods(&refs, &settings, &MeshLimits::default(), &|| false)
}

/// What holds for any input that is accepted.
fn sound(chain: &LodChain) {
    let mut triangles = chain.triangles;
    let mut error = 0.0;
    for level in &chain.levels {
        assert!(level.triangles > 0 && level.triangles < triangles);
        assert!(level.error.is_finite() && level.error >= error);
        (triangles, error) = (level.triangles, level.error);
        for part in &level.parts {
            assert!(part.indices.len().is_multiple_of(3));
            assert!(
                part.indices
                    .iter()
                    .all(|i| (*i as usize) < part.positions.len())
            );
        }
    }
    if let Some(sizes) = lod_sizes(&chain.errors(), chain.radius, 1.0) {
        assert!(sizes.windows(2).all(|p| p[1] < p[0]) && sizes.iter().all(|s| *s > 0.0));
    }
}

/// A bumpy sheet of `n` by `n` squares.
fn sheet(n: u32) -> Part {
    let mut part = Part::default();
    for j in 0..=n {
        for i in 0..=n {
            let bump = ((i * 7 + j * 13) % 5) as f32 * 0.01;
            part.positions.push([i as f32, j as f32, bump]);
        }
    }
    for j in 0..n {
        for i in 0..n {
            let a = j * (n + 1) + i;
            let (b, c, d) = (a + 1, a + n + 1, a + n + 2);
            part.indices.extend([a, b, d, a, d, c]);
        }
    }
    part
}

#[test]
fn nothing_to_simplify() {
    let empty = Part::default();
    let lonely = Part {
        positions: vec![[1.0; 3]; 5],
        ..Default::default()
    };
    let point = Part {
        indices: vec![0, 1, 2, 2, 3, 4],
        ..lonely.clone()
    };
    let line = Part {
        positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]],
        indices: vec![0, 1, 2],
        ..Default::default()
    };
    for parts in [
        vec![],
        vec![empty.clone()],
        vec![lonely],
        vec![point],
        vec![line],
        vec![empty.clone(), empty],
    ] {
        let chain = try_build(&parts).unwrap();
        assert_eq!((chain.levels.len(), chain.stop), (0, Stop::Shape));
    }
}

#[test]
fn malformed_input_names_its_part() {
    let good = sheet(2);
    let bad = |change: fn(&mut Part)| {
        let mut part = good.clone();
        change(&mut part);
        try_build(&[good.clone(), part])
    };
    let part = 1;
    for x in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut p = good.clone();
        p.positions[8][1] = x;
        assert_eq!(
            try_build(&[good.clone(), p]),
            Err(MeshError::NotFinite { part })
        );
    }
    for error in [
        bad(|p| p.normals = vec![[f32::NAN; 3]; 9]),
        bad(|p| p.uv = vec![[f32::INFINITY; 2]; 9]),
        bad(|p| p.colors = vec![[f32::NAN; 4]; 9]),
        bad(|p| p.tangents = vec![[f32::NAN; 4]; 9]),
        bad(|p| {
            p.joints = vec![[0; 4]; 9];
            p.weights = vec![[f32::NAN; 4]; 9];
        }),
    ] {
        assert_eq!(error, Err(MeshError::NotFinite { part }));
    }
    for error in [
        bad(|p| p.indices.truncate(4)),
        bad(|p| p.indices[3] = 9),
        bad(|p| p.indices[3] = u32::MAX),
        bad(|p| p.positions.clear()),
    ] {
        assert_eq!(error, Err(MeshError::Indices { part }));
    }
    for error in [
        bad(|p| p.normals = vec![[0.0; 3]; 8]),
        bad(|p| p.joints = vec![[0; 4]; 9]),
        bad(|p| p.weights = vec![[1.0; 4]; 9]),
    ] {
        assert_eq!(error, Err(MeshError::Attributes { part }));
    }
}

#[test]
fn limits_come_before_the_work() {
    let part = sheet(20);
    let refs = [part.as_ref()];
    let settings = LodSettings::default();
    let calls = Cell::new(0);
    let run = |limits: MeshLimits| {
        build_lods(&refs, &settings, &limits, &|| {
            calls.set(calls.get() + 1);
            false
        })
    };
    let limits = MeshLimits::default();
    let full = run(limits).unwrap();
    assert!(full.levels.len() >= 2);
    let after = calls.get();
    for tight in [
        MeshLimits {
            max_vertices: 440,
            ..limits
        },
        MeshLimits {
            max_triangles: 799,
            ..limits
        },
        MeshLimits {
            max_working_bytes: 1000,
            ..limits
        },
    ] {
        assert_eq!(run(tight), Err(MeshError::Limit));
    }
    assert_eq!(calls.get(), after, "refused before any work");
    assert_eq!(
        run(MeshLimits {
            max_working_bytes: 100_000,
            ..limits
        }),
        Err(MeshError::Limit)
    );
    // Levels that do not fit are left out, the finer ones stay.
    let first: usize =
        full.levels[0].parts[0].positions.len() * 12 + full.levels[0].parts[0].indices.len() * 4;
    let some = run(MeshLimits {
        max_level_bytes: first + 10,
        ..limits
    })
    .unwrap();
    assert_eq!((some.levels.len(), some.stop), (1, Stop::Limit));
    assert_eq!(some.levels[0], full.levels[0]);
    let none = run(MeshLimits {
        max_level_bytes: first - 1,
        ..limits
    })
    .unwrap();
    assert_eq!((none.levels.len(), none.stop), (0, Stop::Limit));
}

#[test]
fn cancellation_ends_it() {
    let part = sheet(60);
    let refs = [part.as_ref()];
    let (settings, limits) = (LodSettings::default(), MeshLimits::default());
    let asked = Cell::new(0);
    let whole = build_lods(&refs, &settings, &limits, &|| {
        asked.set(asked.get() + 1);
        false
    });
    assert!(whole.is_ok() && asked.get() > 5);
    for stop_at in 1..=asked.get() {
        let count = Cell::new(0);
        let result = build_lods(&refs, &settings, &limits, &|| {
            count.set(count.get() + 1);
            count.get() >= stop_at
        });
        assert_eq!(result, Err(MeshError::Cancelled));
        assert_eq!(count.get(), stop_at, "it stops at once");
    }
}

/// Repeated, turned-over and flat triangles and edges of three triangles are left alone; the
/// rest of the sheet is still simplified.
#[test]
fn broken_spots_do_not_spoil_the_rest() {
    let mut part = sheet(30);
    let first: Vec<u32> = part.indices[..60].to_vec();
    part.indices.extend(&first);
    part.indices.extend([0, 0, 1, 5, 5, 5]);
    part.positions.extend([[3.0, 3.0, 9.0], [400.0, 0.0, 0.0]]);
    let tip = 31 * 31;
    let a = 3 * 31 + 3;
    part.indices.extend([a, a + 1, tip]);
    let chain = try_build(&[part.clone()]).unwrap();
    sound(&chain);
    assert_eq!(chain.triangles, 1800 + 20 + 2 + 1);
    assert!(chain.levels[0].triangles <= 1801 / 4);
    assert!(
        chain.radius < 30.0,
        "vertices without a triangle do not count"
    );
    let kept = &chain.levels.last().unwrap().parts[0].positions;
    assert!(kept.contains(&[3.0, 3.0, 9.0]), "the fin stays");

    // Every triangle again, turned over: two layers, which stay as they are.
    let mut double = sheet(10);
    let turned: Vec<u32> = double
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|t| [t[0], t[2], t[1]])
        .collect();
    double.indices.extend(turned);
    let chain = try_build(&[double]).unwrap();
    assert_eq!((chain.levels.len(), chain.stop), (0, Stop::Shape));
}

#[test]
fn a_vertex_of_many_triangles_costs_little() {
    // A disc around one point, and a book of pages at one edge.
    let n = 20_000u32;
    let mut disc = Part {
        positions: vec![[0.0; 3]],
        ..Default::default()
    };
    for i in 0..n {
        let a = i as f32 / n as f32 * std::f32::consts::TAU;
        disc.positions.push([a.cos(), a.sin(), 0.0]);
        disc.indices.extend([0, i + 1, (i + 1) % n + 1]);
    }
    let mut book = Part {
        positions: vec![[0.0; 3], [0.0, 1.0, 0.0]],
        ..Default::default()
    };
    for i in 0..n {
        book.positions.push(disc.positions[i as usize + 1]);
        book.indices.extend([0, 1, i + 2]);
    }
    for part in [disc, book] {
        sound(&try_build(&[part]).unwrap());
    }
}

#[test]
fn extreme_numbers() {
    for scale in [f32::MAX / 40.0, f32::MIN_POSITIVE, 1e-44] {
        let mut part = sheet(20);
        for p in &mut part.positions {
            *p = p.map(|x| x * scale);
        }
        part.uv = part.positions.iter().map(|p| [p[0], -p[1]]).collect();
        part.colors = vec![[f32::MAX; 4]; part.positions.len()];
        part.normals = vec![[0.0, f32::MAX, f32::MAX]; part.positions.len()];
        sound(&try_build(&[part]).unwrap());
    }
    let mut corners = sheet(6);
    for (i, p) in corners.positions.iter_mut().enumerate() {
        *p = p.map(|x| {
            if i % 5 == 0 {
                f32::MAX * (x - 3.0).signum()
            } else {
                x
            }
        });
    }
    sound(&try_build(&[corners]).unwrap());
}

fn number() -> impl Strategy<Value = f32> {
    prop_oneof![
        20 => (0i8..4).prop_map(f32::from),
        4 => -1.0f32..1.0,
        1 => prop::num::f32::NORMAL | prop::num::f32::SUBNORMAL,
    ]
}

fn part() -> impl Strategy<Value = Part> {
    let positions = prop::collection::vec(prop::array::uniform3(number()), 1..40);
    let indices = prop::collection::vec(any::<prop::sample::Index>(), 0..200);
    (
        positions,
        indices,
        any::<[bool; 4]>(),
        any::<u64>(),
        0..200u8,
    )
        .prop_map(|(positions, indices, has, seed, broken)| {
            let n = positions.len();
            let value = |i: usize, k: usize| {
                let mixed = (seed ^ (i * 31 + k) as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
                (mixed >> 61) as f32 - 3.0
            };
            let on = |on: bool| if on { n } else { 0 };
            let mut part = Part {
                indices: indices.iter().map(|i| i.index(n) as u32).collect(),
                normals: (0..on(has[0]))
                    .map(|i| [value(i, 0), value(i, 1), value(i, 2)])
                    .collect(),
                uv: (0..on(has[1]))
                    .map(|i| [value(i, 3), value(i, 4)])
                    .collect(),
                tangents: (0..on(has[1]))
                    .map(|i| [1.0, 0.0, 0.0, value(i, 5)])
                    .collect(),
                colors: (0..on(has[2])).map(|i| [value(i, 6); 4]).collect(),
                joints: (0..on(has[3]))
                    .map(|i| [0, i as u16, u16::MAX, 7])
                    .collect(),
                weights: (0..on(has[3]))
                    .map(|i| [value(i, 7), value(i, 8), 0.5, 0.0])
                    .collect(),
                positions,
            };
            part.indices.truncate(part.indices.len() / 3 * 3);
            match broken {
                0 => part.positions[0][0] = f32::NAN,
                1 => part.indices.push(0),
                2 => part.normals.push([0.0; 3]),
                3 => part.weights.push([0.0; 4]),
                4 => part.indices.extend([0, 0, n as u32]),
                _ => {}
            }
            part
        })
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 1000,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn random_soup(parts in prop::collection::vec(part(), 0..3), max_error in 0.01f32..1.0) {
        let refs: Vec<_> = parts.iter().map(Part::as_ref).collect();
        let settings = LodSettings { max_error, ratio: 0.5, levels: 7 };
        match build_lods(&refs, &settings, &MeshLimits::default(), &|| false) {
            Ok(chain) => sound(&chain),
            Err(error) => prop_assert!(!matches!(error, MeshError::Limit | MeshError::Cancelled)),
        }
    }
}
