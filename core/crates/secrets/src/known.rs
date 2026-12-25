//! The Aho-Corasick automaton over the known values. Only the longest value that ends at a
//! position is kept there: every shorter one is inside it.
//!
//! Go keeps 256 transitions per node, which a full secret store would turn into gigabytes. Here a
//! node takes 14 bytes and there is one per distinct prefix: nodes are numbered breadth first, so
//! the children of a node are neighbours and an edge needs no target. It is built from the sorted
//! values, with no temporary copy of them.

use std::collections::VecDeque;

use zeroize::Zeroize;

use crate::detector::{Finding, Kind};

#[derive(Clone, Copy, Default)]
struct Node {
    /// The children are the nodes from here to the next node's `first_child`.
    first_child: u32,
    fail: u32,
    /// The longest value that ends here; 0 for none.
    length: u32,
}

#[derive(Default)]
pub(crate) struct Automaton {
    /// One more than there are nodes: the last one closes the children of the one before.
    nodes: Vec<Node>,
    /// The byte that leads to each node.
    labels: Vec<u8>,
    kinds: Vec<Option<Kind>>,
}

/// The number of distinct prefixes of the sorted values, the empty one included.
fn count_nodes(values: &[(&[u8], Kind)]) -> usize {
    let mut previous: &[u8] = &[];
    values.iter().fold(1, |count, &(value, _)| {
        let shared = previous.iter().zip(value).take_while(|(a, b)| a == b).count();
        previous = value;
        count + value.len() - shared
    })
}

impl Automaton {
    /// Equal values take one kind, whatever order they came in.
    pub(crate) fn new(mut values: Vec<(&[u8], Kind)>) -> Self {
        values.sort_unstable();
        values.dedup_by(|later, first| later.0 == first.0);
        let count = count_nodes(&values);
        // The store's bounds keep both far under u32.
        if values.is_empty() || u32::try_from(count).is_err() {
            return Self::default();
        }
        let mut out = Self { nodes: Vec::with_capacity(count + 1), labels: Vec::with_capacity(count), kinds: Vec::with_capacity(count) };
        out.labels.push(0);
        out.shape(&values);
        out.link();
        out
    }

    /// Appends the nodes breadth first. A queued entry is the values under one node and its depth.
    fn shape(&mut self, values: &[(&[u8], Kind)]) {
        let mut queue = VecDeque::from([(0, values.len(), 0)]);
        while let Some((mut from, to, depth)) = queue.pop_front() {
            let mut node = Node::default();
            let mut kind = None;
            if from < to && values[from].0.len() == depth {
                node.length = u32::try_from(depth).unwrap_or(u32::MAX);
                kind = Some(values[from].1);
                from += 1;
            }
            node.first_child = u32::try_from(self.labels.len()).unwrap_or(u32::MAX);
            self.nodes.push(node);
            self.kinds.push(kind);
            while from < to {
                let byte = values[from].0[depth];
                let end = from + values[from..to].partition_point(|v| v.0[depth] == byte);
                self.labels.push(byte);
                queue.push_back((from, end, depth + 1));
                from = end;
            }
        }
        let end = u32::try_from(self.labels.len()).unwrap_or(u32::MAX);
        self.nodes.push(Node { first_child: end, ..Node::default() });
    }

    fn children(&self, state: usize) -> std::ops::Range<usize> {
        self.nodes[state].first_child as usize..self.nodes[state + 1].first_child as usize
    }

    /// The state after `byte`, following fail links until one has the edge.
    fn step(&self, mut state: usize, byte: u8) -> usize {
        loop {
            let children = self.children(state);
            if let Ok(at) = self.labels[children.clone()].binary_search(&byte) {
                return children.start + at;
            }
            if state == 0 {
                return 0;
            }
            state = self.nodes[state].fail as usize;
        }
    }

    /// Sets the fail links; the ids are already in breadth-first order.
    fn link(&mut self) {
        for state in 0..self.labels.len() {
            for next in self.children(state) {
                let fail = if state == 0 { 0 } else { self.step(self.nodes[state].fail as usize, self.labels[next]) };
                self.nodes[next].fail = u32::try_from(fail).unwrap_or(0);
                if self.nodes[fail].length > self.nodes[next].length {
                    self.nodes[next].length = self.nodes[fail].length;
                    self.kinds[next] = self.kinds[fail];
                }
            }
        }
    }

    /// The spans of the known values in `text`. A value that is not UTF-8 can end inside a
    /// character: the span then grows to the whole character.
    pub(crate) fn find(&self, text: &str, push: &mut impl FnMut(Finding)) {
        if self.nodes.is_empty() {
            return;
        }
        let mut state = 0;
        for (i, &byte) in text.as_bytes().iter().enumerate() {
            state = self.step(state, byte);
            let Some(kind) = self.kinds[state] else { continue };
            let (mut start, mut end) = (i + 1 - self.nodes[state].length as usize, i + 1);
            while !text.is_char_boundary(start) {
                start -= 1;
            }
            while !text.is_char_boundary(end) {
                end += 1;
            }
            push(Finding { start, end, kind });
        }
    }

    /// What the automaton holds on the heap.
    #[cfg(test)]
    pub(crate) fn heap_bytes(&self) -> usize {
        self.nodes.capacity() * size_of::<Node>() + self.labels.capacity() + self.kinds.capacity() * size_of::<Option<Kind>>()
    }
}

/// The labels spell the values: wipe them.
impl Drop for Automaton {
    fn drop(&mut self) {
        self.labels.zeroize();
    }
}
