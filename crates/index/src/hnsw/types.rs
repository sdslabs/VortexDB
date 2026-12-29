use std::collections::HashMap;
use std::sync::Mutex;

use defs::PointId;
use rand::Rng;

// Compact storage for layered points and adjacency used by `HnswIndex`.
pub struct PointIndexation {
    // Max connections per point per layer (M)
    pub max_connections: usize,
    // Max edges per node on layer 0 (often 2*M)
    pub max_connections_0: usize,
    // Maximum number of layers
    pub max_layer: usize,
    // Dense id n -> PointId
    pub ids: Vec<PointId>,
    // PointId -> dense id n
    pub id_of: HashMap<PointId, u32>,
    // Per-node, per-level neighbor lists (bounded by M/M0)
    pub nodes: Vec<Node>,
    // Layer 0 links back to back; point n owns slots from n * max_connections_0
    pub links0: Vec<u32>,
    // Used layer 0 slots of each point
    pub counts0: Vec<u32>,
    // Optional entry point used for searches/insertions
    pub entry_point: Option<u32>,
    // Level generator used to sample random levels
    pub level_generator: LevelGenerator,
}

impl PointIndexation {
    pub fn node(&self, n: u32) -> Option<&Node> {
        self.nodes.get(n as usize)
    }

    pub fn node_mut(&mut self, n: u32) -> Option<&mut Node> {
        self.nodes.get_mut(n as usize)
    }

    // Adds a node with empty layer 0 slots
    pub fn push_node(&mut self, node: Node) {
        self.nodes.push(node);
        self.links0
            .resize(self.links0.len() + self.max_connections_0, 0);
        self.counts0.push(0);
    }

    // Neighbors of point n at a level
    pub fn links(&self, n: u32, level: usize) -> &[u32] {
        if level == 0 {
            let start = n as usize * self.max_connections_0;
            let count = self.counts0[n as usize] as usize;
            return &self.links0[start..start + count];
        }
        match self.node(n).and_then(|node| node.neighbors.get(level - 1)) {
            Some(list) => list,
            None => &[],
        }
    }

    // Adds one neighbor to a list that still has room
    pub fn push_link(&mut self, n: u32, level: usize, link: u32) {
        if level == 0 {
            let count = self.counts0[n as usize] as usize;
            assert!(count < self.max_connections_0);
            self.links0[n as usize * self.max_connections_0 + count] = link;
            self.counts0[n as usize] += 1;
            return;
        }
        let node = &mut self.nodes[n as usize];
        if node.neighbors.len() < level {
            node.neighbors.resize(level, Vec::new());
        }
        let list = &mut node.neighbors[level - 1];
        list.reserve_exact(1);
        list.push(link);
    }

    pub fn set_links(&mut self, n: u32, level: usize, list: Vec<u32>) {
        if level == 0 {
            assert!(list.len() <= self.max_connections_0);
            let start = n as usize * self.max_connections_0;
            self.links0[start..start + list.len()].copy_from_slice(&list);
            self.counts0[n as usize] = list.len() as u32;
            return;
        }
        let node = &mut self.nodes[n as usize];
        if node.neighbors.len() < level {
            node.neighbors.resize(level, Vec::new());
        }
        node.neighbors[level - 1] = list;
    }
}

// Node with highest level and per-level neighbor lists
#[derive(Clone)]
pub struct Node {
    // Highest level (0-based; level 0 is the base layer)
    pub level: u8,
    // neighbors[level - 1] -> neighbor dense ids at levels 1 and up
    pub neighbors: Vec<Vec<u32>>,
    // Soft-delete flag (skipped by traversals)
    pub deleted: bool,
}

// Level sampling parameters
pub struct LevelGenerator {
    // 1 / ln(M)
    pub level_scale: f64,
}

impl LevelGenerator {
    pub fn from_m(m: usize) -> Self {
        assert!(m >= 2, "LevelGenerator::from_m: m must be >= 2");
        let level_scale = 1.0 / (m as f64).ln();
        Self { level_scale }
    }

    /// Sample a level `L` from an exponential tail: P(L ≥ l) ≈ exp(-l / ln M).
    /// Uses inverse transform: L = floor(-ln(U) * (1/ln M)), capped to `max_layer - 1`.
    pub fn sample_level<R: Rng>(&self, rng: &mut R, max_layer: usize) -> u8 {
        let mut u: f64 = rng.random();
        if u <= 0.0 {
            u = f64::EPSILON;
        }
        if u >= 1.0 {
            u = 1.0 - f64::EPSILON;
        }

        let raw = (-u.ln()) * self.level_scale;
        let l = raw.floor() as usize;
        let capped = l.min(max_layer.saturating_sub(1));
        capped as u8
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HnswStats {
    pub alive: usize,
    pub deleted: usize,
    pub level_histogram: std::collections::BTreeMap<u8, usize>,
}

// Point n is visited in this search when tags[n] == current
#[derive(Default)]
pub struct VisitedList {
    tags: Vec<u16>,
    current: u16,
}

impl VisitedList {
    // Starts a new search over `len` points
    pub fn reset(&mut self, len: usize) {
        if self.tags.len() < len {
            self.tags.resize(len, 0);
        }
        self.current = self.current.wrapping_add(1);
        // the number wrapped, so old tags could match again
        if self.current == 0 {
            self.tags.fill(0);
            self.current = 1;
        }
    }

    // Marks n; returns false if it was already marked in this search
    pub fn insert(&mut self, n: u32) -> bool {
        let tag = &mut self.tags[n as usize];
        if *tag == self.current {
            return false;
        }
        *tag = self.current;
        true
    }
}

// Reuses visited lists across searches, like hnswlib's VisitedListPool
#[derive(Default)]
pub struct VisitedPool {
    lists: Mutex<Vec<VisitedList>>,
}

impl VisitedPool {
    pub fn get(&self, len: usize) -> VisitedList {
        let mut list = self.lists.lock().unwrap().pop().unwrap_or_default();
        list.reset(len);
        list
    }

    pub fn put(&self, list: VisitedList) {
        self.lists.lock().unwrap().push(list);
    }
}
