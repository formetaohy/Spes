use spes_data::{Path, Segment};
use spes_document::NodeId;
use std::collections::{HashMap, HashSet};

#[derive(Default)]
struct TrieNode {
    children: HashMap<Segment, TrieNode>,
    dependents: HashSet<NodeId>,
}

impl TrieNode {
    fn is_empty(&self) -> bool {
        self.children.is_empty() && self.dependents.is_empty()
    }
}

#[derive(Default)]
pub(crate) struct DependencyIndex {
    root: TrieNode,
    by_node: HashMap<NodeId, Vec<Path>>,
}

impl DependencyIndex {
    pub fn clear(&mut self) {
        self.root = TrieNode::default();
        self.by_node.clear();
    }

    pub fn replace(&mut self, node: NodeId, paths: Vec<Path>) {
        self.remove(node);
        for path in &paths {
            let mut current = &mut self.root;
            for segment in path.segments() {
                current = current.children.entry(segment.clone()).or_default();
            }
            current.dependents.insert(node);
        }
        self.by_node.insert(node, paths);
    }

    pub fn remove(&mut self, node: NodeId) {
        let Some(paths) = self.by_node.remove(&node) else {
            return;
        };
        for path in paths {
            remove_path(&mut self.root, path.segments(), node);
        }
    }

    pub fn affected(&self, dirty: &[Path]) -> HashSet<NodeId> {
        let mut result = HashSet::new();
        for path in dirty {
            result.extend(self.root.dependents.iter().copied());
            let mut current = Some(&self.root);
            for segment in path.segments() {
                let Some(trie) = current else {
                    break;
                };
                current = trie.children.get(segment);
                if let Some(trie) = current {
                    result.extend(trie.dependents.iter().copied());
                }
            }
            if let Some(trie) = current {
                collect_subtree(trie, &mut result);
            }
        }
        result
    }
}

fn remove_path(node: &mut TrieNode, segments: &[Segment], target: NodeId) {
    if let Some((first, rest)) = segments.split_first() {
        let Some(child) = node.children.get_mut(first) else {
            return;
        };
        remove_path(child, rest, target);
        if child.is_empty() {
            node.children.remove(first);
        }
    } else {
        node.dependents.remove(&target);
    }
}

fn collect_subtree(node: &TrieNode, result: &mut HashSet<NodeId>) {
    for child in node.children.values() {
        result.extend(child.dependents.iter().copied());
        collect_subtree(child, result);
    }
}
