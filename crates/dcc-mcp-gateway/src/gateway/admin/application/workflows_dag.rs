//! Directed Acyclic Graph (DAG) projection over ordered workflow steps.

use std::collections::{HashMap, HashSet, VecDeque};

use serde::Serialize;

use super::workflows::WorkflowStep;

/// DAG node representing one step in an agent/session workflow execution.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct WorkflowDagNode {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dcc_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    pub depth: usize,
    pub started_ms: u64,
}

/// Directed edge between two workflow step nodes.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct WorkflowDagEdge {
    pub from: String,
    pub to: String,
    pub relation: String,
}

/// Structured workflow DAG with topological depths and cycle-safe critical path.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct WorkflowDag {
    pub nodes: Vec<WorkflowDagNode>,
    pub edges: Vec<WorkflowDagEdge>,
    pub root_ids: Vec<String>,
    pub max_depth: usize,
    pub critical_path_ms: u64,
}

/// Project a chronologically sorted slice of [`WorkflowStep`]s into a [`WorkflowDag`].
#[must_use]
pub fn build_workflow_dag(steps: &[WorkflowStep]) -> WorkflowDag {
    if steps.is_empty() {
        return WorkflowDag::default();
    }

    let n = steps.len();
    let mut id_by_request: HashMap<&str, usize> = HashMap::with_capacity(n);
    let mut id_by_search: HashMap<&str, usize> = HashMap::new();
    let mut seen_ids: HashSet<String> = HashSet::with_capacity(n);
    let mut node_ids: Vec<String> = Vec::with_capacity(n);

    for (idx, step) in steps.iter().enumerate() {
        let mut candidate = step.step_id.clone();
        if !seen_ids.insert(candidate.clone()) {
            candidate = format!("{}#{idx}", step.step_id);
            seen_ids.insert(candidate.clone());
        }
        node_ids.push(candidate);
        if let Some(req_id) = step.request_id.as_deref()
            && !req_id.is_empty()
        {
            id_by_request.entry(req_id).or_insert(idx);
        }
        if step.kind == "search"
            && let Some(search) = step.search.as_ref()
            && !search.search_id.is_empty()
        {
            id_by_search.entry(search.search_id.as_str()).or_insert(idx);
        }
    }

    let mut edge_set: HashSet<(usize, usize)> = HashSet::new();
    let mut raw_edges: Vec<(usize, usize, &'static str)> = Vec::new();
    let mut has_explicit_parent = vec![false; n];

    // 1. Explicit causality edges: `parent_request_id` and `search_followup`.
    for (to_idx, step) in steps.iter().enumerate() {
        if let Some(parent_req) = step.parent_request_id.as_deref()
            && let Some(&from_idx) = id_by_request.get(parent_req)
            && from_idx != to_idx
            && edge_set.insert((from_idx, to_idx))
        {
            raw_edges.push((from_idx, to_idx, "parent_request"));
            has_explicit_parent[to_idx] = true;
        }
        if step.kind != "search"
            && let Some(search) = step.search.as_ref()
            && let Some(&from_idx) = id_by_search.get(search.search_id.as_str())
            && from_idx != to_idx
            && edge_set.insert((from_idx, to_idx))
        {
            raw_edges.push((from_idx, to_idx, "search_followup"));
            has_explicit_parent[to_idx] = true;
        }
    }

    // 2. Fallback sequential chain within the same session (or unnamed chain) for roots after first.
    let mut prev_by_session: HashMap<&str, usize> = HashMap::new();
    for (idx, step) in steps.iter().enumerate() {
        let session_key = step.session_id.as_deref().unwrap_or("");
        if let Some(&prev_idx) = prev_by_session.get(session_key)
            && !has_explicit_parent[idx]
            && prev_idx != idx
            && edge_set.insert((prev_idx, idx))
        {
            raw_edges.push((prev_idx, idx, "sequence"));
        }
        prev_by_session.insert(session_key, idx);
    }

    // 3. Cycle-safe topological sort (Kahn's algorithm): drop back-edges if input had cycles.
    let mut adj: Vec<Vec<(usize, &'static str)>> = vec![Vec::new(); n];
    let mut indegree = vec![0usize; n];
    for &(from, to, rel) in &raw_edges {
        adj[from].push((to, rel));
        indegree[to] += 1;
    }

    let mut queue: VecDeque<usize> = (0..n).filter(|&i| indegree[i] == 0).collect();
    if queue.is_empty() {
        // Every node is inside a cycle: break cycle cleanly at step 0.
        queue.push_back(0);
        indegree[0] = 0;
    }

    let mut topo_order = Vec::with_capacity(n);
    let mut visited = vec![false; n];
    let mut depth = vec![0usize; n];
    let mut critical_end_ms = vec![0u64; n];
    for i in 0..n {
        critical_end_ms[i] = steps[i].duration_ms.unwrap_or(0);
    }

    while let Some(u) = queue.pop_front() {
        if visited[u] {
            continue;
        }
        visited[u] = true;
        topo_order.push(u);
        for &(v, _) in &adj[u] {
            if visited[v] {
                continue;
            }
            depth[v] = depth[v].max(depth[u] + 1);
            let candidate_ms = critical_end_ms[u].saturating_add(steps[v].duration_ms.unwrap_or(0));
            critical_end_ms[v] = critical_end_ms[v].max(candidate_ms);
            indegree[v] = indegree[v].saturating_sub(1);
            if indegree[v] == 0 {
                queue.push_back(v);
            }
        }
        // If cycle broke queue prematurely, pick next unvisited index deterministically.
        if queue.is_empty()
            && topo_order.len() < n
            && let Some(next_idx) = (0..n).find(|&i| !visited[i])
        {
            indegree[next_idx] = 0;
            queue.push_back(next_idx);
        }
    }

    let root_ids: Vec<String> = (0..n)
        .filter(|&i| depth[i] == 0)
        .map(|i| node_ids[i].clone())
        .collect();
    let max_depth = depth.iter().copied().max().unwrap_or(0);
    let critical_path_ms = critical_end_ms.iter().copied().max().unwrap_or(0);

    let nodes: Vec<WorkflowDagNode> = steps
        .iter()
        .enumerate()
        .map(|(i, step)| WorkflowDagNode {
            id: node_ids[i].clone(),
            kind: step.kind.clone(),
            label: step.title.clone(),
            status: step.status.clone(),
            dcc_type: step.dcc_type.clone(),
            tool: step.tool.clone(),
            duration_ms: step.duration_ms,
            depth: depth[i],
            started_ms: step.sort_ms,
        })
        .collect();

    // Keep edges ordered cleanly without cycles (u precedes v in topo_order).
    let mut topo_pos = vec![0usize; n];
    for (pos, &node_idx) in topo_order.iter().enumerate() {
        topo_pos[node_idx] = pos;
    }
    let edges: Vec<WorkflowDagEdge> = raw_edges
        .into_iter()
        .filter(|&(from, to, _)| topo_pos[from] < topo_pos[to])
        .map(|(from, to, rel)| WorkflowDagEdge {
            from: node_ids[from].clone(),
            to: node_ids[to].clone(),
            relation: rel.to_string(),
        })
        .collect();

    WorkflowDag {
        nodes,
        edges,
        root_ids,
        max_depth,
        critical_path_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::admin::application::workflows::WorkflowSearchSignal;

    fn step(
        step_id: &str,
        kind: &str,
        request_id: Option<&str>,
        parent_request_id: Option<&str>,
        search_id: Option<&str>,
        dcc_type: &str,
        duration_ms: u64,
        sort_ms: u64,
    ) -> WorkflowStep {
        WorkflowStep {
            step_id: step_id.to_string(),
            kind: kind.to_string(),
            title: step_id.to_string(),
            timestamp: "2026-01-01T00:00:00Z".to_string(),
            status: "completed".to_string(),
            success: Some(true),
            request_id: request_id.map(str::to_string),
            trace_id: None,
            parent_request_id: parent_request_id.map(str::to_string),
            session_id: Some("sess-1".to_string()),
            dcc_type: Some(dcc_type.to_string()),
            instance_id: None,
            tool: Some("tool_op".to_string()),
            transport: None,
            duration_ms: Some(duration_ms),
            search: search_id.map(|id| WorkflowSearchSignal {
                search_id: id.to_string(),
                ..WorkflowSearchSignal::default()
            }),
            links: None,
            sort_ms,
        }
    }

    #[test]
    fn builds_branched_multi_dcc_dag_with_critical_path() {
        let steps = vec![
            step("search-1", "search", None, None, Some("s1"), "maya", 5, 100),
            step(
                "call-maya",
                "call",
                Some("req-1"),
                None,
                Some("s1"),
                "maya",
                50,
                110,
            ),
            step(
                "child-houdini",
                "call",
                Some("req-2"),
                Some("req-1"),
                None,
                "houdini",
                80,
                120,
            ),
            step(
                "child-maya-fast",
                "call",
                Some("req-3"),
                Some("req-1"),
                None,
                "maya",
                15,
                125,
            ),
        ];

        let dag = build_workflow_dag(&steps);
        assert_eq!(dag.root_ids, vec!["search-1"]);
        assert_eq!(dag.max_depth, 2);
        // Critical path: search-1 (5) -> call-maya (50) -> child-houdini (80) = 135 ms.
        assert_eq!(dag.critical_path_ms, 135);
        assert!(dag.edges.iter().any(|e| e.from == "search-1"
            && e.to == "call-maya"
            && e.relation == "search_followup"));
        assert!(dag.edges.iter().any(|e| e.from == "call-maya"
            && e.to == "child-houdini"
            && e.relation == "parent_request"));
    }

    #[test]
    fn dag_guards_against_self_parent_and_cycles() {
        let steps = vec![
            step("a", "call", Some("ra"), Some("rb"), None, "maya", 10, 100),
            step("b", "call", Some("rb"), Some("ra"), None, "maya", 20, 110),
            step("self", "call", Some("rs"), Some("rs"), None, "maya", 5, 120),
        ];
        let dag = build_workflow_dag(&steps);
        assert_eq!(dag.nodes.len(), 3);
        assert!(!dag.edges.iter().any(|e| e.from == e.to));
    }
}
