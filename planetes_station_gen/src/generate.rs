//! The generator. See the crate docs for the algorithm.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use bevy_math::{IVec3, UVec3};
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};

use crate::catalog::{ConnectorDef, RoomCatalog, RoomKind};
use crate::grid::Facing;
use crate::layout::{DoorState, Doorway, Entrance, LootSpawn, PlacedRoom, RoomRef, StationLayout};
use crate::settings::GenSettings;

/// Generates a station from `entrance` inward. Deterministic for a given seed, catalog and
/// settings. See the crate docs for the algorithm and [`GenSettings`] for the knobs.
///
/// If no room can be placed (not even the first fits, or `max_rooms`, `max_pieces` or
/// `max_depth` is 0), the layout has no rooms and a single `Capped { room: Entrance }`
/// doorway.
///
/// [`StationLayout::seed`] is always the base seed (the requested one, or the random one
/// picked for `seed: None`), whichever attempt produced the layout, so passing it back
/// reproduces the layout. [`StationLayout::attempt`] says which attempt that was.
pub fn generate(
    catalog: &RoomCatalog,
    settings: &GenSettings,
    entrance: Entrance,
) -> StationLayout {
    let seed = settings.seed.unwrap_or_else(rand::random);
    let min_rooms = settings.min_rooms.min(settings.max_rooms) as usize;
    let size = |l: &StationLayout| (l.room_count(), l.rooms.len());
    let mut best: Option<StationLayout> = None;
    for attempt in 0..settings.max_attempts.max(1) {
        // The base seed is mixed before the attempt is folded in, so retries of nearby base
        // seeds don't share runs (with `seed + attempt`, attempt a of s would be attempt
        // a - 1 of s + 1).
        let attempt_seed = if attempt == 0 {
            seed
        } else {
            splitmix64(splitmix64(seed) ^ u64::from(attempt))
        };
        let mut layout = Generator::new(catalog, settings, entrance, attempt_seed).run();
        layout.seed = seed;
        layout.attempt = attempt;
        if layout.room_count() >= min_rooms {
            return layout;
        }
        if best.as_ref().is_none_or(|b| size(&layout) > size(b)) {
            best = Some(layout);
        }
    }
    best.unwrap_or_default()
}

/// Derives retry seeds from the requested one.
fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Hallway cells walked through one hallway piece from the cell of connector `a` to the
/// cell of connector `b`, both included.
fn walk(a: IVec3, b: IVec3) -> u32 {
    (a - b).abs().element_sum().unsigned_abs() + 1
}

/// How much `Room` weight grows, at most, as a corridor nears `max_hallway_run`.
const ROOM_RAMP: f32 = 3.0;

/// Hallway-only loops shorter than this are always forbidden, whatever
/// `GenSettings::min_loop_length` says. Loops on the grid have an even number of cells, so
/// this only rules out the 4-cell ring around a 2x2 window (a solid column).
pub(crate) const MIN_LOOP_FLOOR: u32 = 5;

/// The shortest hallway-only loop a placement may close: `min_loop_length`, at least
/// [`MIN_LOOP_FLOOR`].
pub(crate) fn min_loop(settings: &GenSettings) -> u32 {
    settings.min_loop_length.max(MIN_LOOP_FLOOR)
}

/// Per hallway connector, the hallway cells on the shortest hallway-only path to it from
/// another one (see [`Generator::hallway_dists`]).
type Dists = HashMap<(usize, usize), u32>;

/// One def in one rotation, precomputed.
struct Variant {
    def: usize,
    kind: RoomKind,
    quarter_turns: u8,
    size: UVec3,
    connectors: Vec<ConnectorDef>,
}

/// A way to fill the cell in front of an unconnected connector.
struct Candidate {
    variant: usize,
    /// Which of the variant's connectors attaches to the connector being grown.
    attach: usize,
    origin: IVec3,
    /// Other connectors this placement would join (closing loops): unconnected connectors of
    /// existing rooms on the same faces, whether skipped or not tried yet.
    joins: usize,
    /// Connectors this placement would leave unconnected facing free cells (new frontier).
    opens: usize,
    /// How many (new open connector, other unconnected connector) pairs this placement
    /// would leave right next to each other (each a one-piece bridge away from a loop).
    near: usize,
    weight: f32,
}

/// A connector of a placed room, in world space.
struct WorldConnector {
    cell: IVec3,
    facing: Facing,
}

/// What a placed piece's connector is joined to by an Open doorway.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Link {
    /// Not in a doorway yet.
    None,
    Entrance,
    /// Connector `.1` of piece `.0`.
    Piece(usize, usize),
}

/// An existing connector a candidate would connect to (by attaching or joining), as far as
/// the corridor rules care.
#[derive(Clone, Copy)]
struct External {
    /// Which of the candidate's connectors.
    connector: usize,
    /// Hallway cells from the nearest room (or the entrance) to that doorway.
    run: u32,
    /// Whether the other side is a `Room` piece.
    room: bool,
    /// The other side as (piece, connector), when it is a `Hallway` piece: a placement that
    /// connects to two of these closes a hallway-only loop.
    hallway: Option<(usize, usize)>,
}

struct Generator<'a> {
    catalog: &'a RoomCatalog,
    settings: &'a GenSettings,
    entrance: Entrance,
    seed: u64,
    rng: StdRng,
    variants: Vec<Variant>,
    rooms: Vec<PlacedRoom>,
    /// How many of `rooms` are of kind `Room`.
    room_count: usize,
    room_connectors: Vec<Vec<WorldConnector>>,
    /// Per piece and connector, what it is joined to.
    links: Vec<Vec<Link>>,
    /// Per piece and connector: hallway cells on the shortest hallway-only path from the
    /// doorway of a room (or the entrance) to this connector's doorway, the cells of this
    /// piece included. `0` for the connectors of `Room` pieces. Kept up to date by
    /// [`Generator::update_runs`]; only meaningful for unconnected connectors.
    runs: Vec<Vec<u32>>,
    /// Doorways so far. Only Open ones until [`Generator::settle`], the one place a door is
    /// closed.
    doors: Vec<Doorway>,
    /// Cell -> room index.
    occupied: HashMap<IVec3, usize>,
    /// Every connector not yet in a doorway, by (cell, facing) -> (room, connector). A piece
    /// placed with a connector on the same face joins it (an Open doorway).
    unconnected: HashMap<(IVec3, Facing), (usize, usize)>,
    /// Connectors facing a free cell, still to try, in insertion order; may hold stale
    /// (already joined) entries.
    frontier: Vec<(usize, usize)>,
    /// Connectors growth tried and left unconnected, in that order. They stay in
    /// `unconnected` (joinable) and are what the bridging pass walks.
    skipped: Vec<(usize, usize)>,
    bounds: Option<(IVec3, IVec3)>,
}

impl<'a> Generator<'a> {
    fn new(
        catalog: &'a RoomCatalog,
        settings: &'a GenSettings,
        entrance: Entrance,
        seed: u64,
    ) -> Self {
        let variants = catalog
            .rooms
            .iter()
            .enumerate()
            .flat_map(|(def, room)| {
                (0..4u8).map(move |quarter_turns| Variant {
                    def,
                    kind: room.kind,
                    quarter_turns,
                    size: room.rotated_size(quarter_turns),
                    connectors: room.rotated_connectors(quarter_turns).collect(),
                })
            })
            .collect();
        Self {
            catalog,
            settings,
            entrance,
            seed,
            rng: StdRng::seed_from_u64(seed),
            variants,
            rooms: Vec::new(),
            room_count: 0,
            room_connectors: Vec::new(),
            links: Vec::new(),
            runs: Vec::new(),
            doors: Vec::new(),
            occupied: HashMap::new(),
            unconnected: HashMap::new(),
            frontier: Vec::new(),
            skipped: Vec::new(),
            bounds: None,
        }
    }

    fn run(mut self) -> StationLayout {
        self.grow();
        self.bridge();
        self.settle();
        self.finish()
    }

    /// Places the first piece, then attaches pieces to random frontier connectors until the
    /// frontier is empty. Connectors that get nothing are just skipped (left unconnected).
    fn grow(&mut self) {
        let first = self.entrance.cell + self.entrance.facing.offset();
        // The entrance counts as depth 0, so `max_rooms` / `max_depth` of 0 place nothing.
        if self.can_grow(first, 0) {
            let candidates = self.candidates(first, self.entrance.facing.opposite(), None);
            if let Some(c) = self.choose(candidates) {
                self.place(c, RoomRef::Entrance, 0);
            }
        }
        while !self.frontier.is_empty() {
            let i = self.rng.random_range(0..self.frontier.len());
            let (room, connector) = self.frontier.swap_remove(i);
            if let Some((cell, facing)) = self.still_unconnected(room, connector)
                && !self.try_attach(room, connector, cell, facing)
            {
                self.skipped.push((room, connector));
            }
        }
    }

    /// Tries to attach a piece to one unconnected connector. `false` (skipped) when a limit
    /// is reached, it is randomly pruned, or nothing fits. (The cell in front is never taken
    /// while the connector is unconnected: a piece placed there joins it.) A skipped
    /// connector stays joinable: any later piece in front of it must join it.
    fn try_attach(&mut self, room: usize, connector: usize, cell: IVec3, facing: Facing) -> bool {
        let target = cell + facing.offset();
        let depth = self.rooms[room].depth;
        if !self.can_grow(target, depth) || self.random_skip(depth) {
            return false;
        }
        let mut candidates = self.candidates(target, facing.opposite(), Some((cell, facing)));
        // A corridor that has run long enough ends in a room, if one fits.
        let s = self.settings;
        let is_room = |c: &Candidate| self.variants[c.variant].kind == RoomKind::Room;
        if self.runs[room][connector] >= s.max_hallway_run.max(s.min_hallway_run)
            && candidates.iter().any(is_room)
        {
            candidates.retain(is_room);
        }
        match self.choose(candidates) {
            Some(c) => {
                self.place(c, RoomRef::Room(room), depth);
                true
            }
            None => false,
        }
    }

    /// Bridging pass: each connector growth left unconnected (and no later piece joined)
    /// is, with chance `loop_bias`, offered one last piece that joins at least one other
    /// unconnected connector and leaves no new one facing a free cell, if one fits.
    ///
    /// Connectors growth never tried all face the entrance side (by the wall rule, no
    /// unconnected connector faces an occupied cell), so `skipped` covers every unconnected
    /// connector a piece could still go in front of.
    /// `max_rooms` does not stop bridging hallways (only bridging rooms).
    fn bridge(&mut self) {
        for i in 0..self.skipped.len() {
            let (room, connector) = self.skipped[i];
            let Some((cell, facing)) = self.still_unconnected(room, connector) else {
                continue;
            };
            let target = cell + facing.offset();
            let depth = self.rooms[room].depth;
            if !self.can_place(target, depth) || self.rng.random::<f32>() >= self.settings.loop_bias
            {
                continue;
            }
            let mut candidates = self.candidates(target, facing.opposite(), Some((cell, facing)));
            candidates.retain(|c| c.joins > 0 && c.opens == 0);
            if let Some(c) = self.choose(candidates) {
                self.place(c, RoomRef::Room(room), depth);
            }
        }
    }

    /// Closes every connector still unconnected with a Capped doorway: the only place a door
    /// is closed. By the wall rule (see [`Self::walls_ok`]) each of them faces a cell no
    /// piece occupies, so closed doors only mark the edge of the station, never a door
    /// between two pieces. With no rooms, the entrance itself is capped.
    fn settle(&mut self) {
        if self.rooms.is_empty() {
            self.doors.push(Doorway {
                cell: self.entrance.cell,
                facing: self.entrance.facing,
                state: DoorState::Capped {
                    room: RoomRef::Entrance,
                },
            });
            return;
        }
        // In room and connector order, so the result doesn't depend on hash order.
        for (room, connectors) in self.room_connectors.iter().enumerate() {
            for (i, wc) in connectors.iter().enumerate() {
                if self.unconnected.get(&(wc.cell, wc.facing)) == Some(&(room, i)) {
                    self.doors.push(Doorway {
                        cell: wc.cell,
                        facing: wc.facing,
                        state: DoorState::Capped {
                            room: RoomRef::Room(room),
                        },
                    });
                }
            }
        }
        self.unconnected.clear();
    }

    /// `(cell, facing)` of a room's connector if it is still unconnected.
    fn still_unconnected(&self, room: usize, connector: usize) -> Option<(IVec3, Facing)> {
        let wc = &self.room_connectors[room][connector];
        let key = (wc.cell, wc.facing);
        (self.unconnected.get(&key) == Some(&(room, connector))).then_some(key)
    }

    /// Whether growth may put a piece in `target`, grown from a room at `depth`:
    /// [`Self::can_place`], and `max_rooms` isn't reached yet.
    fn can_grow(&self, target: IVec3, depth: u32) -> bool {
        self.room_count < self.settings.max_rooms as usize && self.can_place(target, depth)
    }

    /// Whether any piece may go in `target`, grown from a room at `depth`: the cell is free
    /// and `max_pieces` / `max_depth` allow one more. (`max_extent` is checked by `fits`,
    /// `max_rooms` for `Room` candidates by `candidates`.)
    fn can_place(&self, target: IVec3, depth: u32) -> bool {
        self.is_free(target)
            && self.rooms.len() < self.settings.max_pieces as usize
            && depth < self.settings.max_depth
    }

    /// Random pruning: whether to leave a connector unconnected (off below `min_rooms`).
    fn random_skip(&mut self, depth: u32) -> bool {
        let s = self.settings;
        if self.room_count < s.min_rooms.min(s.max_rooms) as usize {
            return false;
        }
        let rooms = self.room_count as f32 / s.max_rooms.max(1) as f32;
        let pieces = self.rooms.len() as f32 / s.max_pieces.max(1) as f32;
        let depth = depth as f32 / s.max_depth.max(1) as f32;
        let progress = rooms.max(pieces).max(depth).min(1.0);
        let chance = s.cap_chance + s.cap_chance_growth * progress;
        self.rng.random::<f32>() < chance.clamp(0.0, 1.0)
    }

    /// Cells no piece may occupy: the entrance cell and, if enabled, its side of the
    /// entrance plane.
    fn blocked(&self, cell: IVec3) -> bool {
        let rel = cell - self.entrance.cell;
        if self.settings.keep_entrance_side_clear {
            rel.dot(self.entrance.facing.offset()) <= 0
        } else {
            rel == IVec3::ZERO
        }
    }

    /// Neither taken by a room nor blocked.
    fn is_free(&self, cell: IVec3) -> bool {
        !self.occupied.contains_key(&cell) && !self.blocked(cell)
    }

    fn kind_weight(&self, kind: RoomKind) -> f32 {
        match kind {
            RoomKind::Hallway => self.settings.hallway_weight,
            RoomKind::Room => self.settings.room_weight,
        }
    }

    /// The corridor rules for a candidate connecting to `externals` (its attachment and
    /// joins):
    /// - a `Room` never connects to another `Room`, and every hallway-only path from it to
    ///   another room (or the entrance) is at least `min_hallway_run` cells: each
    ///   external's run must be. A `Room` connecting to two hallway connectors also closes
    ///   a hallway-only path from itself back into itself, through the hallways already
    ///   between those two: for every two of them, the shortest hallway-only path between
    ///   them ([`Self::hallway_dists`]) must be at least `min_hallway_run` cells (or not
    ///   exist);
    /// - a hallway must not complete a shorter path between two rooms (or from a room back
    ///   into itself): for every two externals, their runs plus the cells walked through
    ///   the hallway between them must be at least `min_hallway_run`.
    ///
    /// Paths a placement creates all go through it, and the runs and `dists` are shortest
    /// distances, so this keeps the rule for the whole station. `dists` caches
    /// [`Self::hallway_dists`] per existing connector, shared with [`Self::loop_ok`].
    fn corridor_ok(
        &self,
        variant: &Variant,
        externals: &[External],
        dists: &mut HashMap<(usize, usize), Dists>,
    ) -> bool {
        let min = self.settings.min_hallway_run;
        match variant.kind {
            RoomKind::Room => {
                if !externals.iter().all(|e| !e.room && e.run >= min) {
                    return false;
                }
                for (i, a) in externals.iter().enumerate() {
                    let Some(from) = a.hallway else {
                        continue;
                    };
                    for b in &externals[i + 1..] {
                        let Some(to) = b.hallway else {
                            continue;
                        };
                        let from_dists = dists
                            .entry(from)
                            .or_insert_with(|| self.hallway_dists(from));
                        if from_dists.get(&to).is_some_and(|&d| d < min) {
                            return false;
                        }
                    }
                }
                true
            }
            RoomKind::Hallway => externals.iter().enumerate().all(|(i, a)| {
                externals[i + 1..].iter().all(|b| {
                    let through = walk(
                        variant.connectors[a.connector].cell.as_ivec3(),
                        variant.connectors[b.connector].cell.as_ivec3(),
                    );
                    a.run.saturating_add(through).saturating_add(b.run) >= min
                })
            }),
        }
    }

    /// The loop rule for a candidate connecting to `externals`: a hallway connecting to two
    /// existing hallway connectors closes a hallway-only loop through itself, of the cells
    /// walked through it between them plus the shortest hallway-only path between them
    /// already there. Every such loop must be at least [`min_loop`] cells.
    ///
    /// Every loop a placement creates goes through it, and a shortest loop never enters a
    /// piece twice, so checking this for every placement keeps the rule for the station.
    /// Loops through a `Room` are not limited here: [`Self::corridor_ok`] keeps every
    /// hallway-only path between two of a room's doorways at least `min_hallway_run` cells
    /// (whether the hallways or the room closed it), and [`Self::window_ok`] rules out the
    /// 2x2 ring for every piece kind.
    /// `dists` caches [`Self::hallway_dists`] per existing connector.
    fn loop_ok(
        &self,
        variant: &Variant,
        externals: &[External],
        dists: &mut HashMap<(usize, usize), Dists>,
    ) -> bool {
        if variant.kind != RoomKind::Hallway {
            return true;
        }
        let min = min_loop(self.settings);
        for (i, a) in externals.iter().enumerate() {
            let Some(from) = a.hallway else {
                continue;
            };
            for b in &externals[i + 1..] {
                let Some(to) = b.hallway else {
                    continue;
                };
                let from_dists = dists
                    .entry(from)
                    .or_insert_with(|| self.hallway_dists(from));
                let Some(&existing) = from_dists.get(&to) else {
                    continue;
                };
                let through = walk(
                    variant.connectors[a.connector].cell.as_ivec3(),
                    variant.connectors[b.connector].cell.as_ivec3(),
                );
                if existing + through < min {
                    return false;
                }
            }
        }
        true
    }

    /// The window rule for `variant` placed at `origin`. The placement must not complete a
    /// 2x2 window, in any axis plane, where all four cells are occupied, not all by one
    /// piece, and all four inner faces are passable. A face is passable when both of its
    /// cells are in the same piece, or when it is an Open doorway, counting the doorways
    /// this placement would open. Such a ring, of any piece kinds, reads as a solid column
    /// in one bigger space. [`Self::loop_ok`] only sees hallway-only loops; this also
    /// catches rings through a room, such as a loop out of a 1x1 room and back into it.
    ///
    /// `externals` are the doorways the placement opens (its attachment and joins). Only a
    /// window with a cell of the new piece can change, and one not wholly inside it has
    /// cells of both the new piece and others. Going around its four inner faces crosses
    /// between the two at least twice, and each crossing must be a doorway this placement
    /// opens. So a placement that opens fewer than two doorways (most of them) needs no
    /// check, and otherwise only the 4 windows around each doorway it opens are checked.
    fn window_ok(&self, variant: &Variant, origin: IVec3, externals: &[External]) -> bool {
        if externals.len() < 2 {
            return true;
        }
        /// Stands for the new piece in `piece`.
        const NEW: usize = usize::MAX;
        let end = origin + variant.size.as_ivec3();
        let inside = |c: IVec3| c.cmpge(origin).all() && c.cmplt(end).all();
        let piece = |c: IVec3| {
            if inside(c) {
                Some(NEW)
            } else {
                self.occupied.get(&c).copied()
            }
        };
        // Whether the face between `a` and `a + step` is passable (false if either cell is
        // free).
        let passable = |a: IVec3, step: IVec3| {
            let b = a + step;
            let (Some(p), Some(q)) = (piece(a), piece(b)) else {
                return false;
            };
            if p == q {
                return true;
            }
            // Doorways are only on walls: a floor or ceiling between two pieces is solid.
            let Some(facing) = Facing::ALL.into_iter().find(|f| f.offset() == step) else {
                return false;
            };
            let (new_cell, old_cell, out) = if p == NEW {
                (a, b, facing)
            } else if q == NEW {
                (b, a, facing.opposite())
            } else {
                // Two existing pieces: an Open doorway links the connectors on both sides.
                return self.room_connectors[p]
                    .iter()
                    .zip(&self.links[p])
                    .any(|(k, &l)| k.cell == a && k.facing == facing && l != Link::None);
            };
            // The placement opens a doorway wherever one of its connectors meets an
            // unconnected one: the attachment and every join.
            variant
                .connectors
                .iter()
                .any(|k| origin + k.cell.as_ivec3() == new_cell && k.facing == out)
                && self.unconnected.contains_key(&(old_cell, out.opposite()))
        };
        externals.iter().all(|e| {
            let k = &variant.connectors[e.connector];
            let cell = origin + k.cell.as_ivec3();
            let step = k.facing.offset();
            // The doorway's two cells, from the minimum one along `u`; the window extends
            // to either side of them along one of the two other axes.
            let (low, u) = (cell.min(cell + step), step.abs());
            let others = if u.x != 0 {
                [IVec3::Y, IVec3::Z]
            } else {
                [IVec3::X, IVec3::Y]
            };
            others.into_iter().all(|v| {
                [low, low - v].into_iter().all(|c| {
                    !(passable(c, u) && passable(c, v) && passable(c + u, v) && passable(c + v, u))
                })
            })
        })
    }

    /// From hallway connector `start` (of a hallway piece), the hallway cells walked to
    /// every other connector of a hallway piece reachable through hallways only, both end
    /// cells included: a Dijkstra over the connectors a path enters pieces by, like
    /// [`Self::update_runs`].
    fn hallway_dists(&self, start: (usize, usize)) -> Dists {
        let cells = &self.room_connectors;
        let mut exits = Dists::new();
        let mut entry: Dists = HashMap::from([(start, 0)]);
        let mut heap = BinaryHeap::from([Reverse((0u32, start.0, start.1))]);
        while let Some(Reverse((d, h, c))) = heap.pop() {
            if entry.get(&(h, c)).is_some_and(|&b| b < d) {
                continue;
            }
            for c2 in 0..cells[h].len() {
                if c2 == c {
                    continue;
                }
                let nd = d.saturating_add(walk(cells[h][c].cell, cells[h][c2].cell));
                let best = exits.entry((h, c2)).or_insert(nd);
                *best = (*best).min(nd);
                if let Link::Piece(q, qc) = self.links[h][c2]
                    && self.rooms[q].kind == RoomKind::Hallway
                    && entry.get(&(q, qc)).is_none_or(|&b| nd < b)
                {
                    entry.insert((q, qc), nd);
                    heap.push(Reverse((nd, q, qc)));
                }
            }
        }
        exits
    }

    /// The run and kind of the existing connector on face `key`, for [`External`].
    fn external(&self, connector: usize, key: (IVec3, Facing)) -> External {
        match self.unconnected.get(&key) {
            Some(&(room, c)) => {
                let is_room = self.rooms[room].kind == RoomKind::Room;
                External {
                    connector,
                    run: self.runs[room][c],
                    room: is_room,
                    hallway: (!is_room).then_some((room, c)),
                }
            }
            // Only the entrance is attached to without being a connector.
            None => External {
                connector,
                run: 0,
                room: false,
                hallway: None,
            },
        }
    }

    /// Every placement whose connector faces `facing` from `target`, fitting free space and
    /// keeping the wall rule (none of its connectors faces another piece's plain wall, and
    /// [`Self::walls_ok`]), the corridor rules ([`Self::corridor_ok`]), the loop rule
    /// ([`Self::loop_ok`]) and the window rule ([`Self::window_ok`]). Every connector facing
    /// a connector across the new piece's boundary is joined by the placement, and the rules
    /// are checked with all of those joins: a placement whose forced joins break a rule is
    /// rejected, never placed with the doors left unjoined. `from` is the connector being
    /// grown (`None` for the entrance; excluded from the join count). `Room` candidates
    /// get more weight the longer the corridor they end (see `max_hallway_run`).
    fn candidates(
        &self,
        target: IVec3,
        facing: Facing,
        from: Option<(IVec3, Facing)>,
    ) -> Vec<Candidate> {
        let s = self.settings;
        let mut out = Vec::new();
        let mut per_def = vec![0usize; self.catalog.rooms.len()];
        // Free cells in front of other unconnected connectors, with whose they are, for the
        // `near` score. Sorted so the result doesn't depend on hash order.
        let mut open_targets: Vec<(IVec3, (usize, usize))> = self
            .unconnected
            .iter()
            .filter(|&(&k, _)| Some(k) != from)
            .map(|(&(cell, facing), &owner)| (cell + facing.offset(), owner))
            .filter(|&(t, _)| self.is_free(t))
            .collect();
        open_targets.sort_unstable_by_key(|(t, _)| t.to_array());
        let min_loop = min_loop(s);
        let mut dists: HashMap<(usize, usize), Dists> = HashMap::new();
        let rooms_left = self.room_count < s.max_rooms as usize;
        // The run at the connector being grown, and the extra `Room` weight it earns.
        let from_key = from.unwrap_or((target + facing.offset(), facing.opposite()));
        let from_external = self.external(0, from_key);
        let run = from_external.run;
        let ramp = if s.max_hallway_run > s.min_hallway_run {
            let t = run.saturating_sub(s.min_hallway_run) as f32
                / (s.max_hallway_run - s.min_hallway_run) as f32;
            1.0 + ROOM_RAMP * t.min(1.0)
        } else {
            1.0
        };
        let mut externals = Vec::new();
        for (v, variant) in self.variants.iter().enumerate() {
            let def = &self.catalog.rooms[variant.def];
            let mut weight = def.weight * self.kind_weight(def.kind);
            if variant.kind == RoomKind::Room {
                if !rooms_left {
                    continue;
                }
                weight *= ramp;
            }
            if weight <= 0.0 {
                continue;
            }
            for (attach, c) in variant.connectors.iter().enumerate() {
                if c.facing != facing {
                    continue;
                }
                let origin = target - c.cell.as_ivec3();
                if !self.fits(origin, variant.size, variant.kind) {
                    continue;
                }
                externals.clear();
                externals.push(External {
                    connector: attach,
                    ..from_external
                });
                let (mut joins, mut opens, mut near) = (0, 0, 0);
                let mut faces_wall = false;
                let end = origin + variant.size.as_ivec3();
                let inside = |c: IVec3| c.cmpge(origin).all() && c.cmplt(end).all();
                for (i, other) in variant.connectors.iter().enumerate() {
                    if i == attach {
                        continue;
                    }
                    let cell = origin + other.cell.as_ivec3();
                    let beyond = cell + other.facing.offset();
                    let key = (beyond, other.facing.opposite());
                    // Never `from`: that face is the attachment's own, and a validated def
                    // has no duplicate connectors.
                    if self.unconnected.contains_key(&key) {
                        joins += 1;
                        externals.push(self.external(i, key));
                    } else if self.is_free(beyond) {
                        opens += 1;
                        // Only count the ones a bridge could close without breaking the loop
                        // rule: a hallway-only loop through this piece, the bridge (1 cell
                        // if both face the same free cell, else at least 2) and the existing
                        // hallways back to the connector grown from. This only models the
                        // loop back through `from`: shorter loops through the piece's joins,
                        // and the window rule, are not checked, so it is an optimistic soft
                        // score for the loop bias. `loop_ok` and `window_ok` decide when the
                        // bridging piece is actually placed.
                        let walked = walk(c.cell.as_ivec3(), other.cell.as_ivec3());
                        for &(t, owner) in &open_targets {
                            let gap = (t - beyond).abs().element_sum();
                            if gap > 1 || inside(t) {
                                continue;
                            }
                            let hallway_loop = variant.kind == RoomKind::Hallway
                                && self.rooms[owner.0].kind == RoomKind::Hallway;
                            let existing =
                                from_external
                                    .hallway
                                    .filter(|_| hallway_loop)
                                    .and_then(|f| {
                                        dists
                                            .entry(f)
                                            .or_insert_with(|| self.hallway_dists(f))
                                            .get(&owner)
                                            .copied()
                                    });
                            let too_short = existing
                                .is_some_and(|d| d + walked + gap.unsigned_abs() + 1 < min_loop);
                            if !too_short {
                                near += 1;
                            }
                        }
                    } else if self.occupied.contains_key(&beyond) {
                        // A doorway into another piece's plain wall.
                        faces_wall = true;
                    }
                }
                if faces_wall
                    || !self.walls_ok(variant, origin)
                    || !self.corridor_ok(variant, &externals, &mut dists)
                    || !self.loop_ok(variant, &externals, &mut dists)
                    || !self.window_ok(variant, origin, &externals)
                {
                    continue;
                }
                per_def[variant.def] += 1;
                out.push(Candidate {
                    variant: v,
                    attach,
                    origin,
                    joins,
                    opens,
                    near,
                    weight,
                });
            }
        }
        // Each def gets its catalog weight in total, however many ways it fits.
        for c in &mut out {
            c.weight /= per_def[self.variants[c.variant].def] as f32;
        }
        out
    }

    /// The wall rule, from the outside in: `variant` placed at `origin` must not put a plain
    /// wall in front of an existing unconnected connector. Every unconnected connector facing
    /// into its box needs a connector of the new piece on the same face (the attachment or
    /// a join), so the placement opens a doorway there. The other half (no connector of the
    /// new piece facing another piece's plain wall) is checked in [`Self::candidates`].
    /// Together they keep every unconnected connector facing an unoccupied cell, so `settle`
    /// only closes doors at the edge of the station.
    fn walls_ok(&self, variant: &Variant, origin: IVec3) -> bool {
        let size = variant.size.as_ivec3();
        let end = origin + size;
        let inside = |c: IVec3| c.cmpge(origin).all() && c.cmplt(end).all();
        for y in 0..size.y {
            for z in 0..size.z {
                for x in 0..size.x {
                    let local = IVec3::new(x, y, z);
                    let cell = origin + local;
                    for facing in Facing::ALL {
                        let outside = cell + facing.offset();
                        if inside(outside)
                            || !self.unconnected.contains_key(&(outside, facing.opposite()))
                        {
                            continue;
                        }
                        let matched = variant
                            .connectors
                            .iter()
                            .any(|k| k.cell.as_ivec3() == local && k.facing == facing);
                        if !matched {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }

    /// Whether a piece of `kind` fits at `origin`: inside `max_extent`, on free cells, and
    /// for a `Room`, no other `Room` cell within `room_spacing` of its box.
    fn fits(&self, origin: IVec3, size: UVec3, kind: RoomKind) -> bool {
        let end = origin + size.as_ivec3() - IVec3::ONE;
        let (lo, hi) = self
            .bounds
            .map_or((origin, end), |(lo, hi)| (lo.min(origin), hi.max(end)));
        // Clamp so a huge extent doesn't wrap to a negative i32 (and mean "nothing fits").
        let max_extent = self
            .settings
            .max_extent
            .min(UVec3::splat(i32::MAX as u32))
            .as_ivec3();
        if (hi - lo + IVec3::ONE).cmpgt(max_extent).any() {
            return false;
        }
        let size = size.as_ivec3();
        for y in 0..size.y {
            for z in 0..size.z {
                for x in 0..size.x {
                    if !self.is_free(origin + IVec3::new(x, y, z)) {
                        return false;
                    }
                }
            }
        }
        if kind == RoomKind::Room {
            // Cells strictly between the two boxes on the axis where they are furthest
            // apart. A spacing beyond `i32::MAX` is no different from `i32::MAX` (no two
            // boxes on the grid are further apart).
            let gap = i32::try_from(self.settings.room_spacing).unwrap_or(i32::MAX);
            let end = origin + size;
            let too_close = self.rooms.iter().any(|r| {
                r.kind == RoomKind::Room
                    && (origin - r.end()).max(r.origin - end).max_element() < gap
            });
            if too_close {
                return false;
            }
        }
        true
    }

    /// Frontier connectors that can still grow (unconnected, facing a free cell).
    fn live_frontier(&self) -> usize {
        self.frontier
            .iter()
            .filter_map(|&(room, connector)| self.still_unconnected(room, connector))
            .filter(|(cell, facing)| self.is_free(*cell + facing.offset()))
            .count()
    }

    fn choose(&mut self, mut candidates: Vec<Candidate>) -> Option<Candidate> {
        if candidates.is_empty() {
            return None;
        }
        // Keep the station alive until `min_rooms`: if nothing else can grow, prefer pieces
        // that leave new connectors facing free cells (joins add no frontier).
        let s = self.settings;
        if self.room_count < s.min_rooms.min(s.max_rooms) as usize && self.live_frontier() == 0 {
            let keeps_going = |c: &Candidate| c.opens > 0;
            if candidates.iter().any(keeps_going) {
                candidates.retain(keeps_going);
            }
        }
        // Loop bias: only the placements that join the most other unconnected connectors, or
        // failing that, the ones that end up next to the most (set up a loop for a later
        // piece).
        let max_joins = candidates.iter().map(|c| c.joins).max().unwrap_or(0);
        let max_near = candidates.iter().map(|c| c.near).max().unwrap_or(0);
        if (max_joins > 0 || max_near > 0) && self.rng.random::<f32>() < self.settings.loop_bias {
            if max_joins > 0 {
                candidates.retain(|c| c.joins == max_joins);
            } else {
                candidates.retain(|c| c.near == max_near);
            }
        }
        let total: f32 = candidates.iter().map(|c| c.weight).sum();
        let mut pick = self.rng.random::<f32>() * total;
        let mut chosen = candidates.len() - 1;
        for (i, c) in candidates.iter().enumerate() {
            if pick < c.weight {
                chosen = i;
                break;
            }
            pick -= c.weight;
        }
        Some(candidates.swap_remove(chosen))
    }

    /// Places `c`, attached to `parent`'s connector in front of it. Its other connectors
    /// join any unconnected connector on the same face (a loop); the rest stay unconnected
    /// (by the wall rule they face no piece), and the ones facing a free cell join the
    /// frontier. Nothing is closed here; whatever stays unconnected is capped by `settle`.
    ///
    /// Joins only add edges, so they can only shorten door distances: `max_depth` (checked
    /// by `can_grow` on the parent) and `max_extent` (`fits`) still hold. The wall, corridor,
    /// loop and window rules were checked for every attachment and join by `candidates`.
    fn place(&mut self, c: Candidate, parent: RoomRef, parent_depth: u32) {
        let variant = &self.variants[c.variant];
        let index = self.rooms.len();
        let room = PlacedRoom {
            def: variant.def,
            kind: variant.kind,
            origin: c.origin,
            size: variant.size,
            quarter_turns: variant.quarter_turns,
            depth: parent_depth + 1,
        };
        let end = room.end() - IVec3::ONE;
        self.bounds = Some(self.bounds.map_or((room.origin, end), |(lo, hi)| {
            (lo.min(room.origin), hi.max(end))
        }));
        for cell in room.cells() {
            self.occupied.insert(cell, index);
        }
        if room.kind == RoomKind::Room {
            self.room_count += 1;
        }
        let connectors: Vec<WorldConnector> = variant
            .connectors
            .iter()
            .map(|k| WorldConnector {
                cell: c.origin + k.cell.as_ivec3(),
                facing: k.facing,
            })
            .collect();
        let mut links = vec![Link::None; connectors.len()];
        self.rooms.push(room);

        // The attaching connector: the doorway lives on the parent's side.
        let attach = &connectors[c.attach];
        let parent_cell = attach.cell + attach.facing.offset();
        let parent_facing = attach.facing.opposite();
        links[c.attach] = match self.unconnected.remove(&(parent_cell, parent_facing)) {
            Some((p, pc)) => {
                self.links[p][pc] = Link::Piece(index, c.attach);
                Link::Piece(p, pc)
            }
            None => Link::Entrance,
        };
        self.doors.push(Doorway {
            cell: parent_cell,
            facing: parent_facing,
            state: DoorState::Open {
                a: parent,
                b: RoomRef::Room(index),
            },
        });

        // The other connectors: join, or stay unconnected (and grow if facing a free cell).
        for (i, k) in connectors.iter().enumerate() {
            if i == c.attach {
                continue;
            }
            let beyond = k.cell + k.facing.offset();
            if let Some((other, oc)) = self.unconnected.remove(&(beyond, k.facing.opposite())) {
                self.links[other][oc] = Link::Piece(index, i);
                links[i] = Link::Piece(other, oc);
                self.doors.push(Doorway {
                    cell: k.cell,
                    facing: k.facing,
                    state: DoorState::Open {
                        a: RoomRef::Room(index),
                        b: RoomRef::Room(other),
                    },
                });
            } else {
                self.unconnected.insert((k.cell, k.facing), (index, i));
                if self.is_free(beyond) {
                    self.frontier.push((index, i));
                }
            }
        }
        self.room_connectors.push(connectors);
        self.links.push(links);
        self.update_runs();
    }

    /// Recomputes [`Generator::runs`]: a multi-source Dijkstra over hallway pieces, from
    /// every doorway between a hallway and a room (or the entrance).
    fn update_runs(&mut self) {
        let cells = &self.room_connectors;
        let is_hallway = |p: usize| self.rooms[p].kind == RoomKind::Hallway;
        let mut runs: Vec<Vec<u32>> = self
            .rooms
            .iter()
            .zip(cells)
            .map(|(r, c)| {
                let fill = if r.kind == RoomKind::Room {
                    0
                } else {
                    u32::MAX
                };
                vec![fill; c.len()]
            })
            .collect();
        // Best known distance to each hallway connector a path enters by.
        let mut entry: HashMap<(usize, usize), u32> = HashMap::new();
        let mut heap = BinaryHeap::new();
        for (p, links) in self.links.iter().enumerate() {
            if !is_hallway(p) {
                continue;
            }
            for (c, link) in links.iter().enumerate() {
                let source = match *link {
                    Link::Entrance => true,
                    Link::Piece(q, _) => !is_hallway(q),
                    Link::None => false,
                };
                if source {
                    entry.insert((p, c), 0);
                    heap.push(Reverse((0u32, p, c)));
                }
            }
        }
        while let Some(Reverse((d, h, c))) = heap.pop() {
            if entry.get(&(h, c)).is_some_and(|&b| b < d) {
                continue;
            }
            for c2 in 0..cells[h].len() {
                if c2 == c {
                    continue;
                }
                let nd = d.saturating_add(walk(cells[h][c].cell, cells[h][c2].cell));
                runs[h][c2] = runs[h][c2].min(nd);
                if let Link::Piece(q, qc) = self.links[h][c2]
                    && is_hallway(q)
                    && entry.get(&(q, qc)).is_none_or(|&b| nd < b)
                {
                    entry.insert((q, qc), nd);
                    heap.push(Reverse((nd, q, qc)));
                }
            }
        }
        self.runs = runs;
    }

    fn finish(mut self) -> StationLayout {
        let mut layout = StationLayout {
            seed: self.seed,
            attempt: 0,
            rooms: std::mem::take(&mut self.rooms),
            doors: std::mem::take(&mut self.doors),
            loot: Vec::new(),
        };
        // Joins can shorten paths: depth is the shortest door distance.
        let distances = layout.door_distances();
        for (room, d) in layout.rooms.iter_mut().zip(distances) {
            room.depth = d.unwrap_or(room.depth);
        }
        let s = self.settings;
        for (index, room) in layout.rooms.iter().enumerate() {
            let slots = self.catalog.rooms[room.def].loot_slots;
            if slots == 0 {
                continue;
            }
            let chance = (s.loot_chance + s.loot_depth_bonus * room.depth.saturating_sub(1) as f32)
                .clamp(0.0, 1.0);
            // Loot goes on the room's lowest floor, preferring distinct cells.
            let mut floor: Vec<IVec3> = room.cells().filter(|c| c.y == room.origin.y).collect();
            for _ in 0..slots {
                if self.rng.random::<f32>() >= chance {
                    continue;
                }
                let cell = if floor.is_empty() {
                    room.origin
                } else {
                    let i = self.rng.random_range(0..floor.len());
                    floor.swap_remove(i)
                };
                layout.loot.push(LootSpawn {
                    room: index,
                    cell,
                    depth: room.depth,
                });
            }
        }
        layout
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{check_layout, entrance, seeded};

    /// Places a piece at `cell`, attached by its connector facing `facing` to the connector
    /// in front of that.
    fn place_at(g: &mut Generator, cell: IVec3, facing: Facing, parent: RoomRef, depth: u32) {
        let from = (cell + facing.offset(), facing.opposite());
        let c = g
            .candidates(cell, facing, Some(from))
            .into_iter()
            .find(|c| c.origin == cell)
            .expect("a piece fits");
        g.place(c, parent, depth);
    }

    fn all_open(doors: &[Doorway]) -> bool {
        doors
            .iter()
            .all(|d| matches!(d.state, DoorState::Open { .. }))
    }

    const CROSS: &str = r#"(name: "cross", kind: Hallway, size: (1, 1, 1), connectors: [
        (cell: (0, 0, 0), facing: PosX), (cell: (0, 0, 0), facing: NegX),
        (cell: (0, 0, 0), facing: PosZ), (cell: (0, 0, 0), facing: NegZ),
    ])"#;

    #[test]
    fn unconnected_connector_counts_as_join() {
        let catalog = RoomCatalog::from_ron(&format!("(rooms: [{CROSS}])")).expect("valid");
        // Always prune, so trying a connector skips it. The loop closed below is 8 cells.
        let settings = GenSettings {
            cap_chance: 1.0,
            min_rooms: 0,
            min_loop_length: 8,
            ..seeded(0)
        };
        let mut g = Generator::new(&catalog, &settings, entrance(), 0);

        // Room 0 at (0, 0, 3); growth tries its +X connector and skips it.
        let first = IVec3::new(0, 0, 3);
        let c = g
            .candidates(first, Facing::PosZ, None)
            .into_iter()
            .next()
            .expect("a cross fits");
        g.place(c, RoomRef::Entrance, 0);
        assert_eq!(g.still_unconnected(0, 0), Some((first, Facing::PosX)));
        assert!(!g.try_attach(0, 0, first, Facing::PosX));
        g.skipped.push((0, 0));
        assert_eq!(g.rooms.len(), 1);
        assert_eq!(g.still_unconnected(0, 0), Some((first, Facing::PosX)));

        // Rooms 1 to 6 wind around (1, 0, 2) toward the cell in front of the skipped
        // connector, each attached by its connector facing the one before.
        let path = [
            (IVec3::new(0, 0, 2), Facing::PosZ),
            (IVec3::new(0, 0, 1), Facing::PosZ),
            (IVec3::new(1, 0, 1), Facing::NegX),
            (IVec3::new(2, 0, 1), Facing::NegX),
            (IVec3::new(2, 0, 2), Facing::NegZ),
            (IVec3::new(2, 0, 3), Facing::NegZ),
        ];
        for (i, (cell, facing)) in path.into_iter().enumerate() {
            place_at(&mut g, cell, facing, RoomRef::Room(i), i as u32 + 1);
        }
        assert_eq!(g.still_unconnected(0, 0), Some((first, Facing::PosX)));

        // A cross at (1, 0, 3), grown from room 6's -X connector: its -X connector faces
        // the skipped one (a join), -Z faces the free (1, 0, 2) (opens), +Z is on the
        // entrance side.
        let target = IVec3::new(1, 0, 3);
        let from = (IVec3::new(2, 0, 3), Facing::NegX);
        let candidates = g.candidates(target, Facing::PosX, Some(from));
        assert!(!candidates.is_empty());
        for c in &candidates {
            assert_eq!((c.joins, c.opens), (1, 1));
        }

        // `place` does what the score promised: one Open doorway on that face.
        let c = candidates.into_iter().next().expect("non-empty");
        g.place(c, RoomRef::Room(6), 7);
        assert_eq!(g.still_unconnected(0, 0), None);
        let on_face: Vec<_> = g
            .doors
            .iter()
            .filter(|d| {
                (d.cell, d.facing) == (target, Facing::NegX)
                    || (d.cell, d.facing) == (first, Facing::PosX)
            })
            .collect();
        assert_eq!(on_face.len(), 1);
        assert_eq!(
            on_face[0].state,
            DoorState::Open {
                a: RoomRef::Room(7),
                b: RoomRef::Room(0),
            }
        );
        assert!(all_open(&g.doors));
        // 8 pieces, 9 Open doorways (entrance, 7 attachments, 1 join): one loop.
        assert_eq!(g.doors.len() - g.rooms.len(), 1);
    }

    /// A catalog with a cross hallway, a straight 3-cell hallway and a 1x1 room with a door
    /// on every side.
    fn corridor_catalog() -> RoomCatalog {
        RoomCatalog::from_ron(&format!(
            r#"(rooms: [{CROSS},
                (name: "straight", kind: Hallway, size: (1, 1, 3), connectors: [
                    (cell: (0, 0, 0), facing: NegZ), (cell: (0, 0, 2), facing: PosZ),
                ]),
                (name: "box", kind: Room, size: (1, 1, 1), connectors: [
                    (cell: (0, 0, 0), facing: PosX), (cell: (0, 0, 0), facing: NegX),
                    (cell: (0, 0, 0), facing: PosZ), (cell: (0, 0, 0), facing: NegZ),
                ]),
            ])"#
        ))
        .expect("valid")
    }

    fn kinds(candidates: &[Candidate], g: &Generator) -> Vec<RoomKind> {
        let mut kinds: Vec<_> = candidates
            .iter()
            .map(|c| g.variants[c.variant].kind)
            .collect();
        kinds.dedup();
        kinds
    }

    #[test]
    fn rooms_only_after_min_hallway_run() {
        let catalog = corridor_catalog();
        let settings = GenSettings {
            min_hallway_run: 3,
            ..seeded(0)
        };
        let mut g = Generator::new(&catalog, &settings, entrance(), 0);
        // In front of the entrance (a run of 0): hallways only.
        let first = IVec3::new(0, 0, 3);
        let candidates = g.candidates(first, Facing::PosZ, None);
        assert_eq!(kinds(&candidates, &g), [RoomKind::Hallway]);
        // A cross: its connectors are 1 cell from the entrance.
        let c = candidates
            .into_iter()
            .find(|c| g.catalog.rooms[g.variants[c.variant].def].name == "cross")
            .expect("a cross fits");
        g.place(c, RoomRef::Entrance, 0);
        let negz = g.room_connectors[0]
            .iter()
            .position(|k| k.facing == Facing::NegZ)
            .expect("cross has -Z");
        assert_eq!(g.runs[0][negz], 1);
        let target = first + IVec3::NEG_Z;
        let from = Some((first, Facing::NegZ));
        assert_eq!(
            kinds(&g.candidates(target, Facing::PosZ, from), &g),
            [RoomKind::Hallway]
        );
        // A straight 3 more: 4 cells, so a room may follow.
        place_def(&mut g, target, Facing::PosZ, "straight", RoomRef::Room(0));
        assert_eq!(g.rooms[1].origin, IVec3::new(0, 0, 0));
        let negz = g.room_connectors[1]
            .iter()
            .position(|k| k.facing == Facing::NegZ)
            .expect("straight has -Z");
        assert_eq!(g.runs[1][negz], 4);
        let end = IVec3::ZERO;
        let candidates = g.candidates(end + IVec3::NEG_Z, Facing::PosZ, Some((end, Facing::NegZ)));
        assert!(kinds(&candidates, &g).contains(&RoomKind::Room));
    }

    #[test]
    fn no_room_next_to_a_room() {
        let catalog = corridor_catalog();
        for spacing in [0, 1, 2] {
            let settings = GenSettings {
                min_hallway_run: 0,
                max_hallway_run: 0,
                room_spacing: spacing,
                ..seeded(0)
            };
            let mut g = Generator::new(&catalog, &settings, entrance(), 0);
            // With no minimum run, a room may go right at the entrance.
            let first = IVec3::new(0, 0, 3);
            let c = g
                .candidates(first, Facing::PosZ, None)
                .into_iter()
                .find(|c| g.variants[c.variant].kind == RoomKind::Room)
                .expect("a room fits at the entrance");
            g.place(c, RoomRef::Entrance, 0);
            // But never against another room, whatever the spacing.
            let candidates = g.candidates(
                first + IVec3::NEG_Z,
                Facing::PosZ,
                Some((first, Facing::NegZ)),
            );
            assert_eq!(kinds(&candidates, &g), [RoomKind::Hallway]);
        }
    }

    #[test]
    fn room_spacing_keeps_rooms_apart() {
        let catalog = corridor_catalog();
        let at = |spacing: u32| {
            let settings = GenSettings {
                min_hallway_run: 0,
                max_hallway_run: 0,
                room_spacing: spacing,
                ..seeded(0)
            };
            let mut g = Generator::new(&catalog, &settings, entrance(), 0);
            let first = IVec3::new(0, 0, 3);
            let c = g
                .candidates(first, Facing::PosZ, None)
                .into_iter()
                .find(|c| g.variants[c.variant].kind == RoomKind::Room)
                .expect("a room fits");
            g.place(c, RoomRef::Entrance, 0);
            // A cross west of the room, then: can a room go diagonally next to the first?
            place_at(
                &mut g,
                first + IVec3::NEG_X,
                Facing::PosX,
                RoomRef::Room(0),
                1,
            );
            let cross = first + IVec3::NEG_X;
            let candidates = g.candidates(
                cross + IVec3::NEG_Z,
                Facing::PosZ,
                Some((cross, Facing::NegZ)),
            );
            kinds(&candidates, &g).contains(&RoomKind::Room)
        };
        // Spacing 0: a room may touch the first one at a corner; 1: not.
        assert!(at(0));
        assert!(!at(1));
    }

    /// Places the first fitting `name` piece in `target`, attached by its connector facing
    /// `facing` to the connector in front of that (or the entrance, with no parent room).
    fn place_def(g: &mut Generator, target: IVec3, facing: Facing, name: &str, parent: RoomRef) {
        let (from, depth) = match parent {
            RoomRef::Entrance => (None, 0),
            RoomRef::Room(r) => (
                Some((target + facing.offset(), facing.opposite())),
                g.rooms[r].depth,
            ),
        };
        let c = g
            .candidates(target, facing, from)
            .into_iter()
            .find(|c| g.catalog.rooms[g.variants[c.variant].def].name == name)
            .unwrap_or_else(|| panic!("a {name} fits"));
        g.place(c, parent, depth);
    }

    #[test]
    fn hallway_joins_keep_the_min_run() {
        // A 1x3 room 4 hallway cells from the entrance, with doors on the +X wall of both
        // end cells, and a corridor along that wall: a cross closing the corridor back into
        // the room makes a 3-cell path from one of the room's doors to the other, allowed
        // with a min run of 3 but not 4. (The room's middle cell has no door, so this is no
        // 2x2 ring, and the corridor passes it with a 1-cell straight: no doorway may face
        // its plain wall.)
        let catalog = RoomCatalog::from_ron(&format!(
            r#"(rooms: [{CROSS},
                (name: "straight", kind: Hallway, size: (1, 1, 3), connectors: [
                    (cell: (0, 0, 0), facing: NegZ), (cell: (0, 0, 2), facing: PosZ),
                ]),
                (name: "short", kind: Hallway, size: (1, 1, 1), connectors: [
                    (cell: (0, 0, 0), facing: NegZ), (cell: (0, 0, 0), facing: PosZ),
                ]),
                (name: "long", kind: Room, size: (1, 1, 3), connectors: [
                    (cell: (0, 0, 2), facing: PosZ),
                    (cell: (0, 0, 2), facing: PosX), (cell: (0, 0, 0), facing: PosX),
                ]),
            ])"#
        ))
        .expect("valid");
        let joining = |min_hallway_run: u32| {
            let settings = GenSettings {
                min_hallway_run,
                ..seeded(0)
            };
            let mut g = Generator::new(&catalog, &settings, entrance(), 0);
            let at = |x, z| IVec3::new(x, 0, z);
            place_def(
                &mut g,
                at(0, 3),
                Facing::PosZ,
                "straight",
                RoomRef::Entrance,
            );
            place_def(&mut g, at(0, 0), Facing::PosZ, "cross", RoomRef::Room(0));
            place_def(&mut g, at(0, -1), Facing::PosZ, "long", RoomRef::Room(1));
            assert_eq!(g.rooms[2].origin, at(0, -3));
            place_def(&mut g, at(1, -1), Facing::NegX, "cross", RoomRef::Room(2));
            // A cross here would face the room's plain middle wall: not allowed.
            assert!(
                !g.candidates(at(1, -2), Facing::PosZ, Some((at(1, -1), Facing::NegZ)))
                    .iter()
                    .any(|c| g.catalog.rooms[g.variants[c.variant].def].name == "cross")
            );
            place_def(&mut g, at(1, -2), Facing::PosZ, "short", RoomRef::Room(3));
            assert_eq!(g.rooms.len(), 5);
            // Below the last cross: a cross there joins the room's door at (0, 0, -3).
            g.candidates(at(1, -3), Facing::PosZ, Some((at(1, -2), Facing::NegZ)))
                .iter()
                .filter(|c| c.joins > 0)
                .count()
        };
        assert!(joining(3) > 0);
        assert_eq!(joining(4), 0);
    }

    /// Crosses and a dead end (a 1-cell hallway with one door).
    fn dead_end_catalog() -> RoomCatalog {
        RoomCatalog::from_ron(&format!(
            r#"(rooms: [{CROSS},
                (name: "end", kind: Hallway, size: (1, 1, 1), connectors: [
                    (cell: (0, 0, 0), facing: PosZ),
                ]),
            ])"#
        ))
        .expect("valid")
    }

    fn names(candidates: &[Candidate], g: &Generator) -> Vec<String> {
        let mut names: Vec<_> = candidates
            .iter()
            .map(|c| g.catalog.rooms[g.variants[c.variant].def].name.clone())
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    #[test]
    fn no_plain_wall_in_front_of_a_doorway() {
        // Regression: crosses at (0, 3), (0, 2) and (1, 2) leave the first cross's +X door
        // facing the free (1, 3). A cross there would close a 4-cell ring (the loop rule
        // rejects it), and a dead end there used to fit, leaving that door facing the dead
        // end's plain wall: `settle` capped it, a closed door into a hallway.
        let catalog = dead_end_catalog();
        let settings = GenSettings {
            min_hallway_run: 0,
            ..seeded(0)
        };
        let mut g = Generator::new(&catalog, &settings, entrance(), 0);
        let at = |x, z| IVec3::new(x, 0, z);
        place_def(&mut g, at(0, 3), Facing::PosZ, "cross", RoomRef::Entrance);
        place_def(&mut g, at(0, 2), Facing::PosZ, "cross", RoomRef::Room(0));
        place_def(&mut g, at(1, 2), Facing::NegX, "cross", RoomRef::Room(1));
        assert!(g.unconnected.contains_key(&(at(0, 3), Facing::PosX)));
        let from = (at(1, 2), Facing::PosZ);
        let candidates = g.candidates(at(1, 3), Facing::NegZ, Some(from));
        assert!(candidates.is_empty(), "{:?}", names(&candidates, &g));

        // Nothing goes there, so the door is capped facing empty space.
        g.settle();
        let layout = g.finish();
        let capped = layout
            .doors
            .iter()
            .find(|d| (d.cell, d.facing) == (at(0, 3), Facing::PosX))
            .expect("a doorway");
        assert_eq!(
            capped.state,
            DoorState::Capped {
                room: RoomRef::Room(0)
            }
        );
        assert!(!layout.rooms.iter().any(|r| r.contains(capped.other_cell())));
    }

    #[test]
    fn no_doorway_into_a_plain_wall() {
        // A cross at (0, 3) with a dead end below it at (0, 2), and a cross east at (1, 3).
        // Below that, at (1, 2), a cross's -X door would face the dead end's plain wall, so
        // only the dead end fits.
        let catalog = dead_end_catalog();
        let settings = GenSettings {
            min_hallway_run: 0,
            ..seeded(0)
        };
        let mut g = Generator::new(&catalog, &settings, entrance(), 0);
        let at = |x, z| IVec3::new(x, 0, z);
        place_def(&mut g, at(0, 3), Facing::PosZ, "cross", RoomRef::Entrance);
        place_def(&mut g, at(0, 2), Facing::PosZ, "end", RoomRef::Room(0));
        place_def(&mut g, at(1, 3), Facing::NegX, "cross", RoomRef::Room(0));
        let from = (at(1, 3), Facing::NegZ);
        let candidates = g.candidates(at(1, 2), Facing::PosZ, Some(from));
        assert_eq!(names(&candidates, &g), ["end"]);
    }

    #[test]
    fn rings_through_a_room_are_rejected() {
        // Three crosses around the corner of a 1x1 room with a door on every side: the last
        // one would close a ring of 3 hallway cells and the room around a 2x2 window, with
        // all four inner faces open. The loop rule doesn't see it (it goes through a room)
        // and the corridor rules allow it (a 3-cell corridor out of the room and back), but
        // the window rule rejects it.
        let catalog = corridor_catalog();
        let settings = GenSettings {
            min_hallway_run: 3,
            room_spacing: 0,
            ..seeded(0)
        };
        let mut g = Generator::new(&catalog, &settings, entrance(), 0);
        let at = |x, z| IVec3::new(x, 0, z);
        place_def(
            &mut g,
            at(0, 3),
            Facing::PosZ,
            "straight",
            RoomRef::Entrance,
        );
        place_def(&mut g, at(0, 0), Facing::PosZ, "box", RoomRef::Room(0));
        place_def(&mut g, at(1, 0), Facing::NegX, "cross", RoomRef::Room(1));
        place_def(&mut g, at(1, -1), Facing::PosZ, "cross", RoomRef::Room(2));
        assert_eq!(g.rooms.len(), 4);

        let target = at(0, -1);
        let from = (at(1, -1), Facing::NegX);
        let candidates = g.candidates(target, Facing::PosX, Some(from));
        let is_cross = |c: &Candidate| g.catalog.rooms[g.variants[c.variant].def].name == "cross";
        assert!(
            !candidates.iter().any(is_cross),
            "the ring-closing cross fits"
        );
        // Nothing else fits there either: the box's -Z door faces that cell, so any piece
        // there must join it (no plain wall in front of a doorway), and with the attachment
        // that is the ring. Only a cross has both connectors.
        assert!(candidates.is_empty());

        // Forced in anyway, the cross joins the box's -Z door and `tight_rings` sees the
        // ring, which `check_layout` would reject.
        let variant = g
            .variants
            .iter()
            .position(|v| g.catalog.rooms[v.def].name == "cross")
            .expect("a cross variant");
        let attach = g.variants[variant]
            .connectors
            .iter()
            .position(|k| k.facing == Facing::PosX)
            .expect("cross has +X");
        let posz = g.variants[variant]
            .connectors
            .iter()
            .position(|k| k.facing == Facing::PosZ)
            .expect("cross has +Z");
        // Attached to the last cross, joining the box: the ring.
        let ring = [
            g.external(attach, from),
            g.external(posz, (at(0, 0), Facing::NegZ)),
        ];
        assert!(!g.window_ok(&g.variants[variant], target, &ring));
        // Just the attachment: one doorway can't close a ring.
        assert!(g.window_ok(&g.variants[variant], target, &ring[..1]));
        g.place(
            Candidate {
                variant,
                attach,
                origin: target,
                joins: 1,
                opens: 1,
                near: 0,
                weight: 1.0,
            },
            RoomRef::Room(3),
            g.rooms[3].depth,
        );
        let mut layout = g.finish();
        layout.seed = 0;
        assert_eq!(layout.loop_count(), 1);
        assert_eq!(crate::tests::tight_rings(&layout), [at(0, -1)]);
    }

    #[test]
    fn short_hallway_loops_are_rejected() {
        let catalog = RoomCatalog::from_ron(&format!("(rooms: [{CROSS}])")).expect("valid");
        let ring = |min_loop_length: u32, cells: &[IVec3]| {
            let settings = GenSettings {
                min_hallway_run: 0,
                min_loop_length,
                ..seeded(0)
            };
            let mut g = Generator::new(&catalog, &settings, entrance(), 0);
            place_def(&mut g, cells[0], Facing::PosZ, "cross", RoomRef::Entrance);
            // Each next cross attached to the one before it, by the connector facing back.
            let mut fits = true;
            for (i, pair) in cells.windows(2).enumerate() {
                let facing = match pair[0] - pair[1] {
                    IVec3::X => Facing::PosX,
                    IVec3::NEG_X => Facing::NegX,
                    IVec3::Z => Facing::PosZ,
                    _ => Facing::NegZ,
                };
                let from = (pair[1] + facing.offset(), facing.opposite());
                match g
                    .candidates(pair[1], facing, Some(from))
                    .into_iter()
                    .find(|c| c.origin == pair[1])
                {
                    Some(c) => g.place(c, RoomRef::Room(i), i as u32 + 1),
                    None => fits = false,
                }
            }
            if fits {
                // The last cross closed the ring with a join.
                assert_eq!(g.doors.len(), g.rooms.len() + 1);
            }
            fits
        };
        // The last cross joins the first: a 4-cell ring around a 2x2 window, always
        // rejected, even with `min_loop_length` 0.
        let square = [
            IVec3::new(0, 0, 3),
            IVec3::new(1, 0, 3),
            IVec3::new(1, 0, 2),
            IVec3::new(0, 0, 2),
        ];
        assert!(!ring(0, &square));
        assert!(!ring(4, &square));
        // An 8-cell ring around (1, 0, 2): allowed up to a minimum of 8.
        let around = [
            IVec3::new(0, 0, 3),
            IVec3::new(1, 0, 3),
            IVec3::new(2, 0, 3),
            IVec3::new(2, 0, 2),
            IVec3::new(2, 0, 1),
            IVec3::new(1, 0, 1),
            IVec3::new(0, 0, 1),
            IVec3::new(0, 0, 2),
        ];
        assert!(ring(0, &around));
        assert!(ring(8, &around));
        assert!(!ring(9, &around));
        assert!(!ring(10, &around));
    }

    /// How one attempt went, phase by phase.
    struct Phases {
        layout: StationLayout,
        /// Joins (Open doorways beyond one per placed piece) made during growth.
        joins_in_growth: usize,
        /// Joins made by the bridging pass.
        joins_in_bridging: usize,
        /// Pieces the bridging pass placed.
        bridges: usize,
    }

    /// Runs one attempt phase by phase, checking that no door is closed before `settle` and
    /// that `settle` closes exactly the connectors left unconnected.
    fn run_phases(settings: &GenSettings) -> Phases {
        let catalog = RoomCatalog::default_catalog();
        let seed = settings.seed.expect("seeded");
        let mut g = Generator::new(&catalog, settings, entrance(), seed);
        // Every piece is attached by one Open doorway; any more are joins.
        let joins = |g: &Generator| g.doors.len() - g.rooms.len();

        g.grow();
        assert!(all_open(&g.doors), "seed {seed}: capped during growth");
        let joins_in_growth = joins(&g);
        let grown = g.rooms.len();
        g.bridge();
        assert!(all_open(&g.doors), "seed {seed}: capped while bridging");
        let joins_in_bridging = joins(&g) - joins_in_growth;
        let bridges = g.rooms.len() - grown;

        let sort = |v: &mut Vec<((IVec3, Facing), usize)>| {
            v.sort_unstable_by_key(|&((cell, facing), _)| (cell.to_array(), facing as u8));
        };
        let mut left: Vec<_> = g.unconnected.iter().map(|(&k, &(r, _))| (k, r)).collect();
        sort(&mut left);
        let open = g.doors.len();
        g.settle();
        assert!(g.unconnected.is_empty());
        if g.rooms.is_empty() {
            assert!(left.is_empty());
            assert_eq!(
                g.doors.iter().map(|d| d.state).collect::<Vec<_>>(),
                [DoorState::Capped {
                    room: RoomRef::Entrance
                }]
            );
        } else {
            let mut capped: Vec<_> = g.doors[open..]
                .iter()
                .map(|d| match d.state {
                    DoorState::Capped {
                        room: RoomRef::Room(r),
                    } => ((d.cell, d.facing), r),
                    other => panic!("seed {seed}: settle made {other:?}"),
                })
                .collect();
            sort(&mut capped);
            assert_eq!(capped, left, "seed {seed}");
        }

        let mut layout = g.finish();
        layout.seed = seed;
        check_layout(&catalog, settings, entrance(), &layout);
        Phases {
            layout,
            joins_in_growth,
            joins_in_bridging,
            bridges,
        }
    }

    #[test]
    fn only_settle_closes_doors() {
        let catalog = RoomCatalog::default_catalog();
        for seed in 0..300 {
            let phases = run_phases(&seeded(seed));
            // The phases are exactly what `run` does.
            let mut real = Generator::new(&catalog, &seeded(seed), entrance(), seed).run();
            real.seed = seed;
            assert_eq!(format!("{:?}", phases.layout), format!("{real:?}"));
        }
        // Nothing placed: the entrance is the only doorway, Capped.
        for settings in [
            GenSettings {
                max_rooms: 0,
                ..seeded(1)
            },
            GenSettings {
                max_extent: UVec3::ZERO,
                ..seeded(1)
            },
        ] {
            assert!(run_phases(&settings).layout.rooms.is_empty());
        }
    }

    #[test]
    fn skipped_connectors_form_loops() {
        // Skipped connectors stay joinable: later growth and the bridging pass both join
        // them, and every join closes a loop.
        let (mut in_growth, mut in_bridging) = (0, 0);
        for seed in 0..300 {
            let p = run_phases(&seeded(seed));
            assert_eq!(
                p.layout.loop_count(),
                p.joins_in_growth + p.joins_in_bridging,
                "seed {seed}"
            );
            // A bridging piece joins at least one connector.
            assert!(p.joins_in_bridging >= p.bridges, "seed {seed}");
            in_growth += p.joins_in_growth;
            in_bridging += p.joins_in_bridging;
        }
        assert!(in_growth >= 20, "{in_growth} joins during growth");
        assert!(in_bridging >= 20, "{in_bridging} joins by bridging");

        // Without loop bias the bridging pass places nothing.
        for seed in 0..100 {
            let settings = GenSettings {
                loop_bias: 0.0,
                ..seeded(seed)
            };
            let p = run_phases(&settings);
            assert_eq!((p.bridges, p.joins_in_bridging), (0, 0), "seed {seed}");
        }
    }

    #[test]
    fn room_never_closes_a_short_corridor_into_itself() {
        // A corridor runs down x = 1 with crosses at z = -1 and z = -3, 3 hallway cells
        // apart (cross, short, cross). A 1x3 room at x = 0 attached to the first cross has
        // a connector facing the second one, so it would be forced to join it, closing a
        // 3-cell corridor from the room back into itself.
        let catalog = RoomCatalog::from_ron(&format!(
            r#"(rooms: [{CROSS},
            (name: "straight", kind: Hallway, size: (1, 1, 3), connectors: [
                (cell: (0, 0, 0), facing: NegZ), (cell: (0, 0, 2), facing: PosZ)]),
            (name: "short", kind: Hallway, size: (1, 1, 1), connectors: [
                (cell: (0, 0, 0), facing: NegZ), (cell: (0, 0, 0), facing: PosZ)]),
            (name: "long", kind: Room, size: (1, 1, 3), connectors: [
                (cell: (0, 0, 2), facing: PosX), (cell: (0, 0, 0), facing: PosX)]),
        ])"#
        ))
        .expect("valid");
        let entrance = Entrance {
            cell: IVec3::new(1, 0, 4),
            facing: Facing::NegZ,
        };
        let at = |x, z| IVec3::new(x, 0, z);
        for min_hallway_run in [3, 4] {
            let settings = GenSettings {
                min_hallway_run,
                max_hallway_run: 9,
                ..seeded(0)
            };
            let mut g = Generator::new(&catalog, &settings, entrance, 0);
            place_def(
                &mut g,
                at(1, 3),
                Facing::PosZ,
                "straight",
                RoomRef::Entrance,
            );
            place_def(&mut g, at(1, 0), Facing::PosZ, "short", RoomRef::Room(0));
            place_def(&mut g, at(1, -1), Facing::PosZ, "cross", RoomRef::Room(1));
            place_def(&mut g, at(1, -2), Facing::PosZ, "short", RoomRef::Room(2));
            place_def(&mut g, at(1, -3), Facing::PosZ, "cross", RoomRef::Room(3));
            let room = g
                .candidates(at(0, -1), Facing::PosX, Some((at(1, -1), Facing::NegX)))
                .into_iter()
                .find(|c| g.variants[c.variant].kind == RoomKind::Room && c.joins == 1);
            if min_hallway_run > 3 {
                // 3 cells between the two doorways: too short.
                assert!(room.is_none(), "the room closing a 3-cell corridor fits");
                continue;
            }
            // At 3 it is allowed, and the layout is valid.
            g.place(room.expect("the room fits"), RoomRef::Room(2), 3);
            g.settle();
            let mut layout = g.finish();
            layout.seed = 0;
            check_layout(&catalog, &settings, entrance, &layout);
        }
    }
}
