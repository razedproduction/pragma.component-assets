//! The distance between two surfaces, measured without the library's code: points spread evenly
//! over one, and for each the nearest point of the other.
use super::Vec3;
use pragma_assets_mesh::Part;

type Triangle = [Vec3; 3];

pub fn triangles(parts: &[Part]) -> Vec<Triangle> {
    let of = |part: &Part| -> Vec<Triangle> {
        let at = |i: u32| Vec3::from_array(part.positions[i as usize]);
        let list = part.indices.as_chunks::<3>().0;
        list.iter().map(|t| t.map(at)).collect()
    };
    parts.iter().flat_map(of).collect()
}

/// The nearest point by the regions of the plane around a triangle, in barycentric coordinates.
fn distance(p: Vec3, [a, b, c]: Triangle) -> f32 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    let to = |q: Vec3| p.distance(q);
    if d1 <= 0.0 && d2 <= 0.0 {
        return to(a);
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return to(b);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return to(a + ab * (d1 / (d1 - d3)));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return to(c);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return to(a + ac * (d2 / (d2 - d6)));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 >= d3 && d5 >= d6 {
        return to(b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6))));
    }
    let sum = va + vb + vc;
    to(a + ab * (vb / sum) + ac * (vc / sum))
}

/// About `count` points of a surface by area, with every vertex among them.
fn spread(surface: &[Triangle], count: usize) -> Vec<Vec3> {
    let area = |t: &Triangle| (t[1] - t[0]).cross(t[2] - t[0]).length() * 0.5;
    let total: f32 = surface.iter().map(area).sum();
    let mut points = vec![];
    // The additive recurrence of the plastic number fills the unit square evenly.
    let (mut u, mut v, mut owed) = (0.5f32, 0.5f32, 0.0f32);
    for t in surface {
        points.extend(t);
        owed += area(t) / total * count as f32;
        while owed >= 1.0 {
            owed -= 1.0;
            u = (u + 0.754_877_7) % 1.0;
            v = (v + 0.569_840_3) % 1.0;
            let (x, y) = if u + v > 1.0 {
                (1.0 - u, 1.0 - v)
            } else {
                (u, v)
            };
            points.push(t[0] + (t[1] - t[0]) * x + (t[2] - t[0]) * y);
        }
    }
    points
}

/// The largest distance from `count` points of `from` to the surface `to`.
pub fn farthest(from: &[Triangle], to: &[Triangle], count: usize) -> f32 {
    let mut spheres: Vec<(Vec3, f32, Triangle)> = to
        .iter()
        .map(|t| {
            let middle = (t[0] + t[1] + t[2]) * (1.0 / 3.0);
            let radius = t
                .map(|p| p.distance(middle))
                .into_iter()
                .fold(0.0, f32::max);
            (middle, radius, *t)
        })
        .collect();
    // Sorted along one axis: from the point outwards, only triangles within reach count.
    spheres.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
    let widest = spheres.iter().map(|s| s.1).fold(0.0, f32::max);
    let mut worst = 0.0f32;
    for p in spread(from, count) {
        let start = spheres.partition_point(|s| s.0.x < p.x);
        let mut best = f32::INFINITY;
        let mut visit = |s: &(Vec3, f32, Triangle)| {
            if (p.x - s.0.x).abs() - widest > best {
                return false;
            }
            if p.distance(s.0) - s.1 < best {
                best = best.min(distance(p, s.2));
            }
            true
        };
        for s in &spheres[start..] {
            if !visit(s) {
                break;
            }
        }
        for s in spheres[..start].iter().rev() {
            if !visit(s) {
                break;
            }
        }
        worst = worst.max(best);
    }
    worst
}
