//! The Aho-Corasick automaton over the known values. Only the longest value that ends at a
//! position is kept there: every shorter one is inside it.
//!
//! Go keeps 256 transitions per node, which a full secret store would turn into gigabytes; here a
//! node holds only its edges, and fail links are followed while matching.

use zeroize::Zeroize;

use crate::detector::{Finding, Kind};

#[derive(Default)]
struct Node {
    /// Sorted by byte.
    edges: Vec<(u8, u32)>,
    fail: u32,
    /// The longest value that ends here; 0 for none.
    length: usize,
    kind: Option<Kind>,
}

pub(crate) struct Automaton {
    nodes: Vec<Node>,
}

impl Default for Automaton {
    fn default() -> Self {
        Self { nodes: vec![Node::default()] }
    }
}

impl Automaton {
    fn edge(&self, state: usize, byte: u8) -> Option<usize> {
        let edges = &self.nodes[state].edges;
        edges.binary_search_by_key(&byte, |e| e.0).ok().map(|at| edges[at].1 as usize)
    }

    /// The state after `byte`, following fail links until one has the edge.
    fn step(&self, mut state: usize, byte: u8) -> usize {
        loop {
            if let Some(next) = self.edge(state, byte) {
                return next;
            }
            if state == 0 {
                return 0;
            }
            state = self.nodes[state].fail as usize;
        }
    }

    pub(crate) fn insert(&mut self, value: &[u8], kind: Kind) {
        let mut state = 0;
        for &byte in value {
            let at = self.nodes[state].edges.binary_search_by_key(&byte, |e| e.0);
            state = match at {
                Ok(at) => self.nodes[state].edges[at].1 as usize,
                Err(at) => {
                    // The store's bounds keep the node count far under u32.
                    let next = self.nodes.len();
                    let Ok(id) = u32::try_from(next) else { return };
                    self.nodes.push(Node::default());
                    self.nodes[state].edges.insert(at, (byte, id));
                    next
                }
            };
        }
        let node = &mut self.nodes[state];
        // Equal values take one kind, whatever order they came in.
        if node.kind.is_none_or(|old| kind < old) {
            node.length = value.len();
            node.kind = Some(kind);
        }
    }

    /// Sets the fail links, breadth first.
    pub(crate) fn build(&mut self) {
        let mut queue: Vec<usize> = self.nodes[0].edges.iter().map(|e| e.1 as usize).collect();
        let mut at = 0;
        while let Some(&state) = queue.get(at) {
            at += 1;
            for i in 0..self.nodes[state].edges.len() {
                let (byte, next) = self.nodes[state].edges[i];
                let next = next as usize;
                let fail = if state == 0 { 0 } else { self.step(self.nodes[state].fail as usize, byte) };
                self.nodes[next].fail = u32::try_from(fail).unwrap_or(0);
                if self.nodes[fail].length > self.nodes[next].length {
                    self.nodes[next].length = self.nodes[fail].length;
                    self.nodes[next].kind = self.nodes[fail].kind;
                }
                queue.push(next);
            }
        }
    }

    /// The spans of the known values in `text`. A value that is not UTF-8 can end inside a
    /// character: the span then grows to the whole character.
    pub(crate) fn find(&self, text: &str, push: &mut impl FnMut(Finding)) {
        if self.nodes.len() <= 1 {
            return;
        }
        let mut state = 0;
        for (i, &byte) in text.as_bytes().iter().enumerate() {
            state = self.step(state, byte);
            let node = &self.nodes[state];
            let Some(kind) = node.kind else { continue };
            let (mut start, mut end) = (i + 1 - node.length, i + 1);
            while !text.is_char_boundary(start) {
                start -= 1;
            }
            while !text.is_char_boundary(end) {
                end += 1;
            }
            push(Finding { start, end, kind });
        }
    }
}

/// The edges spell the values: wipe them.
impl Drop for Automaton {
    fn drop(&mut self) {
        for node in &mut self.nodes {
            for edge in &mut node.edges {
                edge.zeroize();
            }
        }
    }
}
