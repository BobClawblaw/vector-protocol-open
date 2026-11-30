//! Route finding across the flat 2.5D battlefield.
//!
//! A fixed `NAV_W × NAV_H` grid (~12.5 world units per cell) records, for each
//! grounded medium (land, amphibious, water), how much room each cell centre
//! has. Routes are A* searches over that grid for a body of a given radius,
//! then straightened wherever a straight walk is clear. Structures standing at
//! planning time are passed as discs to keep clear of (`Avoid`).
//!
//! Every quantity is fixed point and ties break by cell index, so a search is
//! deterministic. Because cell indices are not mirror symmetric, the world
//! queries seat 1's routes in seat 0's frame and mirrors the waypoints back.

use crate::fixed::Fixed;
use crate::map::{self, MAX_CLEARANCE, Map, Medium, Terrain};
use crate::vec3::V3;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// Grid resolution across X (1400 / 112 = 12.5 world units per cell).
pub const NAV_W: usize = 112;
/// Grid resolution across Y (920 / 74 ≈ 12.4 world units per cell).
pub const NAV_H: usize = 74;

/// Search expansion budget (covers the entire 8,288-cell battlefield cleanly).
const MAX_EXPANSIONS: usize = 12_000;

/// Spacing of the samples that check a straight walk is clear.
const SAMPLE_STEP: i32 = 4;

const NO_LINK: u32 = u32::MAX;

/// Discs a route must keep its body's centre out of, (centre, radius), the
/// radius already grown by the body's own. A disc that already holds the
/// route's start is ignored, so a unit touching a building can walk away.
pub type Avoid = [(V3, Fixed)];

fn inside(avoid: &Avoid, from: V3, p: V3) -> bool {
    avoid
        .iter()
        .any(|&(c, r)| p.dist2(c) < r * r && from.dist2(c) >= r * r)
}

pub struct Nav {
    centres: Vec<V3>,
    /// Whole world units of room for a body in each grounded medium (land,
    /// amphibious, water), capped at `MAX_CLEARANCE`; 0 means none.
    room: [Vec<u8>; 3],
    /// Up to eight neighbouring cells and the straight-line cost to each.
    links: Vec<[(u32, Fixed); 8]>,
}

impl std::fmt::Debug for Nav {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Nav({} cells)", self.centres.len())
    }
}

impl Nav {
    /// A grid with no cells, for a map still being generated.
    pub(crate) fn empty() -> Nav {
        Nav {
            centres: Vec::new(),
            room: [Vec::new(), Vec::new(), Vec::new()],
            links: Vec::new(),
        }
    }

    pub fn build(map: &Map) -> Nav {
        let count = NAV_W * NAV_H;
        let mut centres = Vec::with_capacity(count);
        for iy in 0..NAV_H {
            for ix in 0..NAV_W {
                centres.push(map::grid_centre(ix, iy, NAV_W, NAV_H));
            }
        }
        let room = |c: V3, medium: Medium| {
            let mut best = Fixed::from_int(MAX_CLEARANCE);
            let mut depth = Fixed::ZERO;
            for f in map.features_near(c) {
                let d = c.dist2(f.centre).sqrt();
                match (f.kind, medium) {
                    (Terrain::Water, Medium::Water) => depth = depth.max(f.radius - d),
                    (Terrain::Water, Medium::Amphibious) => {}
                    _ => best = best.min(d - f.radius),
                }
            }
            if medium == Medium::Water {
                best = best.min(depth);
            }
            best.floor().clamp(0, MAX_CLEARANCE as i64) as u8
        };
        let room = [Medium::Land, Medium::Amphibious, Medium::Water]
            .map(|m| centres.iter().map(|&c| room(c, m)).collect());
        let links = (0..count)
            .map(|cell| {
                let ix = (cell % NAV_W) as i32;
                let iy = (cell / NAV_W) as i32;
                let mut out = [(NO_LINK, Fixed::ZERO); 8];
                let mut k = 0;
                for (dx, dy) in [
                    (1, 0),
                    (-1, 0),
                    (0, 1),
                    (0, -1),
                    (1, 1),
                    (1, -1),
                    (-1, 1),
                    (-1, -1),
                ] {
                    let nx = ix + dx;
                    let ny = iy + dy;
                    if nx < 0 || nx >= NAV_W as i32 || ny < 0 || ny >= NAV_H as i32 {
                        continue;
                    }
                    let other = ny as usize * NAV_W + nx as usize;
                    out[k] = (other as u32, centres[cell].dist2(centres[other]).sqrt());
                    k += 1;
                }
                out
            })
            .collect();
        Nav {
            centres,
            room,
            links,
        }
    }

    /// The cell containing `p`.
    pub fn cell_of(p: V3) -> usize {
        map::grid_cell(p, NAV_W, NAV_H)
    }

    fn open(&self, cell: usize, need: u8, medium: Medium) -> bool {
        let layer = match medium {
            Medium::Land => 0,
            Medium::Amphibious => 1,
            Medium::Water => 2,
            Medium::Free => return true,
        };
        self.room[layer][cell] >= need
    }

    /// Waypoints from `from` to `to` for a body of `radius` in `medium`: cell
    /// centres along the cheapest route, ending at `to`. With `within` above
    /// zero the route may instead end at the first open cell whose centre is
    /// that close to `to`.
    pub fn find(
        &self,
        from: V3,
        to: V3,
        radius: Fixed,
        medium: Medium,
        within: Fixed,
        avoid: &Avoid,
    ) -> Option<Vec<V3>> {
        let need = radius.floor().clamp(1, MAX_CLEARANCE as i64) as u8;
        let (start, goal) = (Nav::cell_of(from), Nav::cell_of(to));
        let blocked = self.blocked(from, avoid);
        let goal_open = self.open(goal, need, medium) && !blocked[goal];
        if !goal_open && within <= Fixed::ZERO {
            return None;
        }
        let near = |c: usize| within > Fixed::ZERO && self.centres[c].dist2(to) <= within * within;
        let h = |c: usize| {
            (self.centres[c].dist2(to).sqrt() - within)
                .max(Fixed::ZERO)
                .raw()
        };
        let mut g = vec![i64::MAX; self.centres.len()];
        let mut came = vec![NO_LINK; self.centres.len()];
        let mut heap = BinaryHeap::new();
        g[start] = 0;
        heap.push(Reverse((h(start), start as u32)));
        let mut expansions = 0;
        while let Some(Reverse((f, cell))) = heap.pop() {
            let cell = cell as usize;
            if (cell == goal && goal_open) || near(cell) {
                let mut route = vec![if cell == goal { to } else { self.centres[cell] }];
                let mut c = came[cell];
                while c != NO_LINK && c as usize != start {
                    route.push(self.centres[c as usize]);
                    c = came[c as usize];
                }
                route.reverse();
                return Some(route);
            }
            if f > g[cell].saturating_add(h(cell)) {
                continue;
            }
            expansions += 1;
            if expansions > MAX_EXPANSIONS {
                return None;
            }
            for &(next, cost) in &self.links[cell] {
                if next == NO_LINK {
                    break;
                }
                let next = next as usize;
                if !self.open(next, need, medium) || blocked[next] {
                    continue;
                }
                let ng = g[cell] + cost.raw();
                if ng < g[next] {
                    g[next] = ng;
                    came[next] = cell as u32;
                    heap.push(Reverse((ng + h(next), next as u32)));
                }
            }
        }
        None
    }

    /// Cells whose centres lie inside an `avoid` disc (see `inside`), found
    /// by walking the links out from each disc's own cell.
    fn blocked(&self, from: V3, avoid: &Avoid) -> Vec<bool> {
        let mut blocked = vec![false; self.centres.len()];
        let mut seen: Vec<usize> = Vec::new();
        for &(c, r) in avoid {
            if from.dist2(c) < r * r {
                continue;
            }
            let reach = r + Fixed::from_int(20);
            let mut todo = vec![Nav::cell_of(c)];
            seen.clear();
            seen.push(todo[0]);
            while let Some(cell) = todo.pop() {
                if self.centres[cell].dist2(c) < r * r {
                    blocked[cell] = true;
                }
                for &(next, _) in &self.links[cell] {
                    if next == NO_LINK {
                        break;
                    }
                    let next = next as usize;
                    if !seen.contains(&next) && self.centres[next].dist2(c) < reach * reach {
                        seen.push(next);
                        todo.push(next);
                    }
                }
            }
        }
        blocked
    }
}

/// Whether a body of `radius` can walk the straight line from `a` to `b`,
/// keeping out of the `avoid` discs.
pub fn line_clear(map: &Map, a: V3, b: V3, radius: Fixed, medium: Medium, avoid: &Avoid) -> bool {
    let steps = (a.dist2(b).sqrt().floor() / SAMPLE_STEP as i64 + 1).min(i32::MAX as i64) as i32;
    (1..=steps).all(|k| {
        let p = map::surface(a + (b - a) * Fixed::from_ratio(k, steps));
        map.clear_for(p, radius, medium) && !inside(avoid, a, p)
    })
}

/// Drops every waypoint the unit can skip by walking straight past it.
pub fn straighten(
    map: &Map,
    from: V3,
    route: &[V3],
    radius: Fixed,
    medium: Medium,
    avoid: &Avoid,
) -> Vec<V3> {
    let mut out = Vec::new();
    let mut anchor = from;
    let mut i = 0;
    while i < route.len() {
        let mut j = i;
        while j + 1 < route.len() && line_clear(map, anchor, route[j + 1], radius, medium, avoid) {
            j += 1;
        }
        out.push(route[j]);
        anchor = route[j];
        i = j + 1;
    }
    out
}
