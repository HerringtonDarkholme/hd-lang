// Weighted grid routing: heap Dijkstra, deque breadth-first search, and set
// visitation.
//
// Ported from main.hd: the same grid, neighbor order and searches. hd's Heap
// is a binary max-heap that sifts through a hole, as std's `BinaryHeap`;
// its Deque a ring buffer, as `VecDeque`; its Set a hash set hashed by
// foldhash, as hashbrown's `HashSet` with its default hasher. `neighbors`
// returns a new list per call, as main.hd's does.

use std::collections::{BinaryHeap, VecDeque};

use hashbrown::HashSet;

fn neighbors(node: usize, width: usize) -> Vec<usize> {
    let mut result = Vec::new();
    if !node.is_multiple_of(width) {
        result.push(node - 1);
    }
    if node % width + 1 < width {
        result.push(node + 1);
    }
    if node >= width {
        result.push(node - width);
    }
    if node + width < width * width {
        result.push(node + width);
    }
    result
}

fn dijkstra(width: usize) -> (i64, usize) {
    let mut distance: Vec<i64> = vec![1_000_000_000; width * width];
    distance[0] = 0;
    let mut pending: BinaryHeap<(i64, usize)> = BinaryHeap::new();
    pending.push((0, 0));
    let mut visited: HashSet<usize> = HashSet::new();
    let mut total: i64 = 0;
    while let Some((weight, node)) = pending.pop() {
        if visited.contains(&node) {
            continue;
        }
        visited.insert(node);
        total -= weight;
        for next in neighbors(node, width) {
            let cost = distance[node] + 1 + ((node * 17 + next * 31) % 9) as i64;
            if cost < distance[next] {
                distance[next] = cost;
                pending.push((-cost, next));
            }
        }
    }
    (total, visited.len())
}

fn breadth_first(width: usize) -> (i64, usize) {
    let mut distance: Vec<i64> = vec![0; width * width];
    let mut pending: VecDeque<usize> = VecDeque::new();
    pending.push_back(0);
    let mut visited: HashSet<usize> = HashSet::new();
    visited.insert(0);
    let mut total: i64 = 0;
    while let Some(node) = pending.pop_front() {
        total += distance[node];
        for next in neighbors(node, width) {
            if !visited.contains(&next) {
                visited.insert(next);
                distance[next] = distance[node] + 1;
                pending.push_back(next);
            }
        }
    }
    (total, visited.len())
}

fn main() {
    let mut weighted: i64 = 0;
    let mut unweighted: i64 = 0;
    let mut visited: usize = 0;
    for round in 0..30 {
        let width = 100 + round % 3;
        let route = dijkstra(width);
        let breadth = breadth_first(width);
        weighted += route.0;
        unweighted += breadth.0;
        visited += route.1 + breadth.1;
    }
    println!("{weighted} {unweighted} {visited}");
}
