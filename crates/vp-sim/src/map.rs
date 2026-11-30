//! Seeded flat 2.5D battlefield generation.
//!
//! The battlefield is a flat widescreen arena (`[-MAP_HALF_X, +MAP_HALF_X]` by
//! `[-MAP_HALF_Y, +MAP_HALF_Y]`, `z = 0`). Positions are fixed-point `V3`
//! points on the `z = 0` ground plane. Terrain is a set of round features
//! (rock massifs and lakes/seas) and metal spots, every one paired with its
//! mirror image under a 180-degree rotation about the vertical (Z) axis,
//! `(x, y, z) -> (-x, -y, z)`. The two bases sit at `(+BASE_X, 0, 0)` and
//! `(-BASE_X, 0, 0)`, so that half-turn maps one seat's world onto the other's
//! exactly while preserving handedness ("turn left" mirrors to "turn left").

use crate::fixed::Fixed;
use crate::nav::Nav;
use crate::rng::Pcg32;
use crate::vec3::V3;
use std::sync::Arc;

/// Half-width of the flat battlefield along X (total width = 1400 world units).
pub const MAP_HALF_X: i32 = 700;
/// Half-height of the flat battlefield along Y (total height = 920 world units).
pub const MAP_HALF_Y: i32 = 460;
/// Starting X coordinate of Seat 0's commander (Seat 1 starts at `-BASE_X`).
pub const BASE_X: i32 = 520;
/// The widest body `Map::clear_for` checks; the index carries every feature
/// within this distance of a cell.
pub const MAX_CLEARANCE: i32 = 10;

/// Spatial index dimensions across the flat map (50u × 51u cells).
const INDEX_W: usize = 28;
const INDEX_H: usize = 18;

/// What a unit may stand in (from its spec's navigation type).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Medium {
    /// Open ground only (`land-small`).
    Land,
    /// Ground and lake beds (`amphibious`).
    Amphibious,
    /// Water only, afloat or submerged (`deepwater`, `underwater`).
    Water,
    /// Anywhere: aircraft and orbital units.
    Free,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Terrain {
    Ground = 0,
    Cliff = 1,
    Water = 2,
}

/// A round terrain feature: everything within `radius` of `centre` (straight
/// line distance on the ground plane) is `kind`.
#[derive(Clone, Copy, Debug)]
pub struct Feature {
    pub centre: V3,
    pub radius: Fixed,
    pub kind: Terrain,
}

#[derive(Clone, Copy, Debug)]
pub struct MetalSpot {
    pub pos: V3,
    pub remaining: Fixed,
}

#[derive(Clone, Debug)]
pub struct Map {
    pub features: Vec<Feature>,
    pub metal_spots: Vec<MetalSpot>,
    /// Five mirror-symmetric neutral control nodes (Uplinks).
    pub uplinks: Vec<V3>,
    pub starts: Vec<V3>,
    pub seed: u64,
    /// Feature indices that may touch each spatial-index cell (a superset; the
    /// exact test is always the distance check).
    index: Vec<Vec<u16>>,
    /// The route-finding grid (shared: it never changes during a match).
    pub nav: Arc<Nav>,
}

/// Unit vertical normal of the flat battlefield (`+Z`).
pub const fn up() -> V3 {
    V3::new(Fixed::ZERO, Fixed::ZERO, Fixed::ONE)
}

/// The 180-degree rotation about Z that maps seat 0's side onto seat 1's.
pub fn mirror(p: V3) -> V3 {
    V3::new(-p.x, -p.y, p.z)
}

/// Clamp `p` onto the flat battlefield ground plane (`z = 0`).
pub fn surface(p: V3) -> V3 {
    let hx = Fixed::from_int(MAP_HALF_X);
    let hy = Fixed::from_int(MAP_HALF_Y);
    V3::new(p.x.max(-hx).min(hx), p.y.max(-hy).min(hy), Fixed::ZERO)
}

/// Local right-handed ground basis `(east, north)` at `p` that rotates with
/// the half-turn `mirror(p)` so `frame(mirror(p)) == (mirror(east), mirror(north))`
/// and `north` points from each seat's half straight across the centre toward
/// the opposing base.
pub fn frame(p: V3) -> (V3, V3) {
    let seat0_half = p.x > Fixed::ZERO || (p.x == Fixed::ZERO && p.y >= Fixed::ZERO);
    if seat0_half {
        (
            V3::new(Fixed::ZERO, Fixed::ONE, Fixed::ZERO),
            V3::new(-Fixed::ONE, Fixed::ZERO, Fixed::ZERO),
        )
    } else {
        (
            V3::new(Fixed::ZERO, -Fixed::ONE, Fixed::ZERO),
            V3::new(Fixed::ONE, Fixed::ZERO, Fixed::ZERO),
        )
    }
}

/// `p` moved `east`, `north` world units along its local frame, clamped to the map.
pub fn offset(p: V3, east: Fixed, north: Fixed) -> V3 {
    let (e, n) = frame(p);
    surface(p + e * east + n * north)
}

/// Unit direction along the ground plane from `p` toward `t`.
pub fn heading(p: V3, t: V3) -> V3 {
    let d = V3::new(t.x - p.x, t.y - p.y, Fixed::ZERO);
    if d.len2() > Fixed::from_ratio(1, 64) {
        return d.with_len(Fixed::ONE);
    }
    frame(p).1
}

/// Flat grid cell index for `p` on a `w × h` grid spanning the battlefield.
pub(crate) fn grid_cell(p: V3, w: usize, h: usize) -> usize {
    let hx = Fixed::from_int(MAP_HALF_X);
    let hy = Fixed::from_int(MAP_HALF_Y);
    let ux = (p.x + hx).div(Fixed::from_int(MAP_HALF_X * 2));
    let uy = (p.y + hy).div(Fixed::from_int(MAP_HALF_Y * 2));
    let ix = (ux * Fixed::from_int(w as i32))
        .floor()
        .clamp(0, w as i64 - 1) as usize;
    let iy = (uy * Fixed::from_int(h as i32))
        .floor()
        .clamp(0, h as i64 - 1) as usize;
    iy * w + ix
}

/// World-plane centre of cell `(ix, iy)` on a `w × h` grid.
pub(crate) fn grid_centre(ix: usize, iy: usize, w: usize, h: usize) -> V3 {
    let x = Fixed::from_ratio(
        (2 * ix as i32 + 1 - w as i32) * MAP_HALF_X,
        w as i32,
    );
    let y = Fixed::from_ratio(
        (2 * iy as i32 + 1 - h as i32) * MAP_HALF_Y,
        h as i32,
    );
    V3::new(x, y, Fixed::ZERO)
}

fn cell_of(p: V3) -> usize {
    grid_cell(p, INDEX_W, INDEX_H)
}

fn cell_bounds(cell: usize) -> (V3, Fixed) {
    let ix = cell % INDEX_W;
    let iy = cell / INDEX_W;
    let centre = grid_centre(ix, iy, INDEX_W, INDEX_H);
    let half_w = Fixed::from_ratio(MAP_HALF_X, INDEX_W as i32);
    let half_h = Fixed::from_ratio(MAP_HALF_Y, INDEX_H as i32);
    let reach = (half_w * half_w + half_h * half_h).sqrt() + Fixed::ONE;
    (centre, reach)
}

impl Map {
    /// What covers the ground at `p`: rock wins over water.
    pub fn terrain(&self, p: V3) -> Terrain {
        let p = surface(p);
        let mut t = Terrain::Ground;
        for &fi in &self.index[cell_of(p)] {
            let f = &self.features[fi as usize];
            if p.dist2(f.centre) < f.radius * f.radius {
                if f.kind == Terrain::Cliff {
                    return Terrain::Cliff;
                }
                t = f.kind;
            }
        }
        t
    }

    /// Land units may not enter rock or water; air ignores terrain.
    pub fn passable_land(&self, p: V3) -> bool {
        self.terrain(p) == Terrain::Ground
    }

    /// Whether a body in `medium` reaching `clearance` from its centre can be
    /// at `p`: no rock within that distance; on land, no water either; afloat,
    /// at least that far inside a lake. Clearance from rock and shore is capped
    /// at `MAX_CLEARANCE`, the margin the index covers.
    pub fn clear_for(&self, p: V3, clearance: Fixed, medium: Medium) -> bool {
        if medium == Medium::Free {
            return true;
        }
        let p = surface(p);
        let c = clearance.min(Fixed::from_int(MAX_CLEARANCE));
        let mut afloat = false;
        for f in self.features_near(p) {
            let d2 = p.dist2(f.centre);
            let reach = f.radius + c;
            match (f.kind, medium) {
                (Terrain::Water, Medium::Water) => {
                    let inside = f.radius - c;
                    afloat |= inside > Fixed::ZERO && d2 <= inside * inside;
                }
                (Terrain::Water, Medium::Amphibious) => {}
                _ if d2 < reach * reach => return false,
                _ => {}
            }
        }
        medium != Medium::Water || afloat
    }

    /// Every feature that may lie within `MAX_CLEARANCE` of `p`.
    pub(crate) fn features_near(&self, p: V3) -> impl Iterator<Item = &Feature> {
        self.index[cell_of(p)]
            .iter()
            .map(|&fi| &self.features[fi as usize])
    }

    /// Whether the straight line from `a` to `b` stays clear of `Terrain::Cliff` mountains.
    /// Exact deterministic fixed-point sampling so Seat 0 and Seat 1 mirror identically.
    pub fn line_clear_of_cliffs(&self, a: V3, b: V3) -> bool {
        let dist = a.dist2(b).sqrt();
        let steps = (dist.floor() as i32) / 4 + 1;
        if steps <= 1 {
            return true;
        }
        let delta = b - a;
        for i in 1..steps {
            let t = Fixed::from_ratio(i, steps);
            let p = surface(a + delta * t);
            if self.terrain(p) == Terrain::Cliff {
                return false;
            }
        }
        true
    }

    /// Whether the point `p` is somewhere a body in `medium` may be.
    pub fn walkable(&self, p: V3, medium: Medium) -> bool {
        match (self.terrain(p), medium) {
            (_, Medium::Free) => true,
            (Terrain::Ground, m) => m != Medium::Water,
            (Terrain::Water, m) => m != Medium::Land,
            (Terrain::Cliff, _) => false,
        }
    }

    /// The metal spot nearest `p` within `within` world units.
    pub fn spot_near(&self, p: V3, within: Fixed) -> Option<usize> {
        let mut best: Option<(usize, Fixed)> = None;
        for (i, s) in self.metal_spots.iter().enumerate() {
            let d = s.pos.dist2(p);
            if d <= within * within && best.is_none_or(|(_, bd)| d < bd) {
                best = Some((i, d));
            }
        }
        best.map(|(i, _)| i)
    }

    /// Nearest metal spot to `from` that is not already taken.
    pub fn nearest_free_metal(&self, taken: &[usize], from: V3) -> Option<usize> {
        let mut best: Option<(usize, Fixed)> = None;
        for (i, s) in self.metal_spots.iter().enumerate() {
            if taken.contains(&i) {
                continue;
            }
            let d = s.pos.dist2(from);
            if best.is_none_or(|(_, bd)| d < bd) {
                best = Some((i, d));
            }
        }
        best.map(|(i, _)| i)
    }

    fn build_index(features: &[Feature]) -> Vec<Vec<u16>> {
        (0..INDEX_W * INDEX_H)
            .map(|cell| {
                let (c, reach) = cell_bounds(cell);
                features
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| {
                        let r = f.radius + reach + Fixed::from_int(MAX_CLEARANCE);
                        f.centre.dist2(c) <= r * r
                    })
                    .map(|(i, _)| i as u16)
                    .collect()
            })
            .collect()
    }

    pub fn generate(seed: u64, players: usize) -> Map {
        let mut rng = Pcg32::new(seed ^ 0x9e37_79b9_7f4a_7c15);
        let starts = if players >= 2 {
            vec![V3::ints(BASE_X, 0, 0), V3::ints(-BASE_X, 0, 0)]
        } else {
            vec![V3::ints(BASE_X, 0, 0)]
        };
        let random_point = |rng: &mut Pcg32, margin: i32| {
            let rx = (MAP_HALF_X - margin).max(1) as u32;
            let ry = (MAP_HALF_Y - margin).max(1) as u32;
            let x = rng.below(2 * rx + 1) as i32 - rx as i32;
            let y = rng.below(2 * ry + 1) as i32 - ry as i32;
            V3::ints(x, y, 0)
        };
        let near_start = |p: V3, gap: i32| {
            starts
                .iter()
                .any(|s| s.dist2(p) < Fixed::from_int(gap) * Fixed::from_int(gap))
        };

        // Five mirror-symmetric neutral control nodes (Uplinks):
        //   0: Dead centre crossroads (0, 0)
        //   1, 2: North & South mid-line flanks (0, -280) and (0, +280)
        //   3, 4: Forward diagonal plateaus (+250, -210) and (-250, +210)
        let uplinks = vec![
            V3::ints(0, 0, 0),
            V3::ints(0, -280, 0),
            V3::ints(0, 280, 0),
            V3::ints(250, -210, 0),
            V3::ints(-250, 210, 0),
        ];
        let near_uplink = |p: V3, gap: i32| {
            uplinks
                .iter()
                .any(|u| u.dist2(p) < Fixed::from_int(gap) * Fixed::from_int(gap))
        };

        // Twin mirrored flanking seas so naval yards and ships have real
        // navigable basins without swallowing the central land corridor.
        let mut features = vec![
            Feature {
                centre: V3::ints(185, 330, 0),
                radius: Fixed::from_int(110),
                kind: Terrain::Water,
            },
            Feature {
                centre: V3::ints(-185, -330, 0),
                radius: Fixed::from_int(110),
                kind: Terrain::Water,
            },
        ];

        // Rock mesas/ridges and scenic lakes in mirrored pairs. Both starter
        // bases, all 5 Uplinks, and the direct central highway (`|y| < r + 32`)
        // stay open so armies always have clean attack lanes and flanking routes.
        let base_feats = features.len();
        let mut feat_tries = 0;
        while features.len() < base_feats + 2 * 22 && feat_tries < 1500 {
            feat_tries += 1;
            let radius = Fixed::from_int(18 + rng.below(25) as i32);
            let r_i = radius.floor() as i32;
            let c = random_point(&mut rng, r_i + 16);
            let kind = if rng.below(100) < 55 {
                Terrain::Cliff
            } else {
                Terrain::Water
            };
            let lane = Fixed::from_int(32);
            if c.y.abs() < radius + lane
                || near_start(c, 130 + r_i)
                || near_uplink(c, 42 + r_i)
            {
                continue;
            }
            features.push(Feature {
                centre: c,
                radius,
                kind,
            });
            features.push(Feature {
                centre: mirror(c),
                radius,
                kind,
            });
        }
        let index = Map::build_index(&features);
        let mut map = Map {
            features,
            metal_spots: Vec::new(),
            uplinks,
            starts: starts.clone(),
            seed,
            index,
            nav: Arc::new(Nav::empty()),
        };

        // Metal: a home patch of four spots by each base, then clusters of two
        // to three spots spread over the arena, each verified clear of cliffs &
        // water so every single spot is 100% buildable.
        let mut spots: Vec<V3> = Vec::new();
        let free = |map: &Map, spots: &[V3], p: V3| {
            p.x.abs() <= Fixed::from_int(MAP_HALF_X - 36)
                && p.y.abs() <= Fixed::from_int(MAP_HALF_Y - 36)
                && map.clear_for(p, Fixed::from_int(8), Medium::Land)
                && spots.iter().all(|s| s.dist2(p) > Fixed::from_int(18 * 18))
                && map
                    .uplinks
                    .iter()
                    .all(|u| u.dist2(p) > Fixed::from_int(36 * 36))
        };
        for (e, n) in [(36, 22), (-36, 22), (34, -28), (-34, -28)] {
            let p = offset(starts[0], Fixed::from_int(e), Fixed::from_int(n));
            spots.push(p);
            spots.push(mirror(p));
        }
        let mut clusters = 0;
        let mut tries = 0;
        while clusters < 16 && tries < 2000 {
            tries += 1;
            let c = random_point(&mut rng, 45);
            if near_start(c, 125) || !map.clear_for(c, Fixed::from_int(8), Medium::Land) {
                continue;
            }
            clusters += 1;
            let count = 2 + rng.below(2) as i32;
            for k in 0..count {
                let dx = Fixed::from_int(rng.below(45) as i32 - 22);
                let dy = Fixed::from_int(rng.below(45) as i32 - 22);
                let p = if k == 0 {
                    c
                } else {
                    surface(V3::new(c.x + dx, c.y + dy, Fixed::ZERO))
                };
                if free(&map, &spots, p) && free(&map, &spots, mirror(p)) {
                    spots.push(p);
                    spots.push(mirror(p));
                }
            }
        }
        map.nav = Arc::new(Nav::build(&map));
        map.metal_spots = spots
            .into_iter()
            .map(|pos| MetalSpot {
                pos,
                remaining: Fixed::from_int(1_000_000),
            })
            .collect();
        map
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mirrored sides are only fair if terrain and resources mirror exactly.
    #[test]
    fn map_is_mirror_symmetric() {
        for seed in 1..6u64 {
            let m = Map::generate(seed, 2);
            assert_eq!(m.starts[1], mirror(m.starts[0]));
            for f in &m.features {
                assert!(
                    m.features.iter().any(|o| o.centre == mirror(f.centre)
                        && o.radius == f.radius
                        && o.kind == f.kind),
                    "seed {seed}: feature at {:?} has no mirror",
                    f.centre
                );
            }
            for s in &m.metal_spots {
                assert!(
                    m.metal_spots.iter().any(|o| o.pos == mirror(s.pos)),
                    "seed {seed}: metal spot {:?} has no mirror",
                    s.pos
                );
            }
            // the exact test agrees across the mirror wherever we sample
            let mut rng = Pcg32::new(seed);
            for _ in 0..2000 {
                let x = Fixed::from_int(rng.below((MAP_HALF_X * 2) as u32) as i32 - MAP_HALF_X);
                let y = Fixed::from_int(rng.below((MAP_HALF_Y * 2) as u32) as i32 - MAP_HALF_Y);
                let p = surface(V3::new(x, y, Fixed::ZERO));
                assert_eq!(m.terrain(p), m.terrain(mirror(p)));
            }
            for u in &m.uplinks {
                assert!(
                    m.uplinks.iter().any(|o| *o == mirror(*u)),
                    "seed {seed}: uplink {:?} has no mirror",
                    u
                );
                assert!(
                    m.passable_land(*u),
                    "seed {seed}: uplink {:?} is not on open ground",
                    u
                );
            }
            assert_eq!(m.uplinks.len(), 5, "seed {seed}: expected 5 uplinks");
            assert!(
                m.metal_spots.len() >= 36,
                "seed {seed}: {} spots",
                m.metal_spots.len()
            );
        }
    }

    /// The index never hides a feature: it agrees with a scan of all of them.
    #[test]
    fn index_matches_full_scan() {
        let m = Map::generate(3, 2);
        let mut rng = Pcg32::new(9);
        for _ in 0..5000 {
            let x = Fixed::from_int(rng.below((MAP_HALF_X * 2) as u32) as i32 - MAP_HALF_X);
            let y = Fixed::from_int(rng.below((MAP_HALF_Y * 2) as u32) as i32 - MAP_HALF_Y);
            let p = surface(V3::new(x, y, Fixed::ZERO));
            let scan = m
                .features
                .iter()
                .filter(|f| p.dist2(f.centre) < f.radius * f.radius)
                .map(|f| f.kind)
                .fold(
                    Terrain::Ground,
                    |t, k| if t == Terrain::Cliff { t } else { k },
                );
            assert_eq!(m.terrain(p), scan);
            let margin = Fixed::from_int(MAX_CLEARANCE);
            let clear = m.features.iter().all(|f| {
                let r = f.radius + margin;
                p.dist2(f.centre) >= r * r
            });
            assert_eq!(m.clear_for(p, margin, Medium::Land), clear);
        }
    }

    #[test]
    fn frame_mirrors() {
        let p = surface(V3::ints(300, -200, 0));
        let (e, n) = frame(p);
        let (me, mn) = frame(mirror(p));
        assert_eq!(me, mirror(e));
        assert_eq!(mn, mirror(n));
        assert_eq!(
            heading(mirror(p), V3::ints(-BASE_X, 0, 0)),
            mirror(heading(p, V3::ints(BASE_X, 0, 0)))
        );
    }
}
