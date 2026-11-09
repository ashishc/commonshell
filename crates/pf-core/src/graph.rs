//! Structural checks for a task tree with dependencies.
//!
//! Rules: at most two levels (task -> subtask); a dependency on a parent task
//! means "wait for all of its subtasks"; a task may not depend on its own
//! ancestor or descendant; and the resulting work graph must be acyclic.

use std::collections::{HashMap, HashSet, VecDeque};

use anyhow::{Result, bail};

#[derive(Debug, Clone)]
pub struct Node<'a> {
    pub key: &'a str,
    pub parent: Option<&'a str>,
    pub deps: Vec<&'a str>,
}

pub fn validate(nodes: &[Node<'_>]) -> Result<()> {
    let by_key: HashMap<&str, &Node> = nodes.iter().map(|n| (n.key, n)).collect();
    if by_key.len() != nodes.len() {
        bail!("duplicate task keys");
    }

    let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
    for n in nodes {
        if let Some(p) = n.parent {
            let Some(parent) = by_key.get(p) else {
                bail!("task {:?} has unknown parent {:?}", n.key, p);
            };
            if p == n.key {
                bail!("task {:?} is its own parent", n.key);
            }
            if parent.parent.is_some() {
                bail!("task {:?} is nested more than two levels deep", n.key);
            }
            children.entry(p).or_default().push(n.key);
        }
    }

    for n in nodes {
        for &d in &n.deps {
            if !by_key.contains_key(d) {
                bail!("task {:?} depends on unknown task {:?}", n.key, d);
            }
            if d == n.key {
                bail!("task {:?} depends on itself", n.key);
            }
            if n.parent == Some(d) || by_key[d].parent == Some(n.key) {
                bail!("task {:?} depends on its own parent or subtask {:?}", n.key, d);
            }
        }
    }

    // Expand to leaves: the units of actual work.
    let leaves_of = |k| children.get(k).cloned().unwrap_or_else(|| vec![k]);
    let leaves: Vec<&str> = nodes.iter().filter(|n| !children.contains_key(n.key)).map(|n| n.key).collect();

    let mut indegree: HashMap<&str, usize> = leaves.iter().map(|&l| (l, 0)).collect();
    let mut edges: HashMap<&str, HashSet<&str>> = HashMap::new();
    for &leaf in &leaves {
        let node = by_key[leaf];
        let inherited = node.parent.map(|p| by_key[p].deps.clone()).unwrap_or_default();
        for d in node.deps.iter().chain(inherited.iter()) {
            for before in leaves_of(*d) {
                if edges.entry(before).or_default().insert(leaf) {
                    *indegree.get_mut(leaf).unwrap() += 1;
                }
            }
        }
    }

    let mut queue: VecDeque<&str> = indegree.iter().filter(|(_, d)| **d == 0).map(|(k, _)| *k).collect();
    let mut seen = 0;
    while let Some(k) = queue.pop_front() {
        seen += 1;
        for &next in edges.get(k).into_iter().flatten() {
            let d = indegree.get_mut(next).unwrap();
            *d -= 1;
            if *d == 0 {
                queue.push_back(next);
            }
        }
    }
    if seen != leaves.len() {
        let mut stuck: Vec<&str> = indegree.iter().filter(|(_, d)| **d > 0).map(|(k, _)| *k).collect();
        stuck.sort();
        bail!("dependency cycle involving {}", stuck.join(", "));
    }
    Ok(())
}

/// Display/storage order: top-level tasks in input order, each followed by its subtasks.
pub fn ordered_indices(nodes: &[Node<'_>]) -> Vec<usize> {
    let mut out = Vec::with_capacity(nodes.len());
    for (i, n) in nodes.iter().enumerate().filter(|(_, n)| n.parent.is_none()) {
        out.push(i);
        out.extend(
            nodes.iter().enumerate().filter(|(_, c)| c.parent == Some(n.key)).map(|(j, _)| j),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n<'a>(key: &'a str, parent: Option<&'a str>, deps: &[&'a str]) -> Node<'a> {
        Node { key, parent, deps: deps.to_vec() }
    }

    #[test]
    fn accepts_valid_tree() {
        let nodes = [
            n("a", None, &[]),
            n("a1", Some("a"), &[]),
            n("a2", Some("a"), &["a1"]),
            n("b", None, &["a"]),
        ];
        validate(&nodes).unwrap();
        assert_eq!(ordered_indices(&nodes), vec![0, 1, 2, 3]);
    }

    #[test]
    fn rejects_cycle_through_parent() {
        // b waits for all of a; a's subtask waits for b.
        let nodes = [n("a", None, &[]), n("a1", Some("a"), &["b"]), n("b", None, &["a"])];
        let err = validate(&nodes).unwrap_err().to_string();
        assert!(err.contains("cycle"), "{err}");
    }

    #[test]
    fn rejects_inherited_cycle() {
        // a1 inherits a's dependency on b; b depends on a1.
        let nodes = [n("a", None, &["b"]), n("a1", Some("a"), &[]), n("b", None, &["a1"])];
        assert!(validate(&nodes).is_err());
    }

    #[test]
    fn rejects_depth_three_and_self_parent_deps() {
        let deep = [n("a", None, &[]), n("b", Some("a"), &[]), n("c", Some("b"), &[])];
        assert!(validate(&deep).is_err());
        let own_parent = [n("a", None, &[]), n("a1", Some("a"), &["a"])];
        assert!(validate(&own_parent).is_err());
    }

    #[test]
    fn rejects_unknown_and_duplicate_keys() {
        assert!(validate(&[n("a", None, &["zzz"])]).is_err());
        assert!(validate(&[n("a", None, &[]), n("a", None, &[])]).is_err());
    }
}
