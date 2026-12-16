// Weighted grid routing: heap Dijkstra, deque breadth-first search, and set
// visitation, on MoonBit core's max-heap PriorityQueue, ring-buffer Deque
// and HashSet. `neighbors` returns a new array per call, as the Rust port's.

///|
fn neighbors(node : Int, width : Int) -> Array[Int] {
  let result = []
  if node % width != 0 {
    result.push(node - 1)
  }
  if node % width + 1 < width {
    result.push(node + 1)
  }
  if node >= width {
    result.push(node - width)
  }
  if node + width < width * width {
    result.push(node + width)
  }
  result
}

///|
fn dijkstra(width : Int) -> (Int64, Int) {
  let distance = Array::make(width * width, 1_000_000_000L)
  distance[0] = 0L
  let pending : @priority_queue.PriorityQueue[(Int64, Int)] = @priority_queue.PriorityQueue::new()
  pending.push((0L, 0))
  let visited : @hashset.HashSet[Int] = @hashset.HashSet::new()
  let mut total = 0L
  while pending.pop() is Some((weight, node)) {
    if visited.contains(node) {
      continue
    }
    visited.add(node)
    total = total - weight
    for next in neighbors(node, width) {
      let cost = distance[node] + 1L + ((node * 17 + next * 31) % 9).to_int64()
      if cost < distance[next] {
        distance[next] = cost
        pending.push((-cost, next))
      }
    }
  }
  (total, visited.length())
}

///|
fn breadth_first(width : Int) -> (Int64, Int) {
  let distance = Array::make(width * width, 0L)
  let pending : @deque.Deque[Int] = @deque.Deque::new()
  pending.push_back(0)
  let visited : @hashset.HashSet[Int] = @hashset.HashSet::new()
  visited.add(0)
  let mut total = 0L
  while pending.pop_front() is Some(node) {
    total = total + distance[node]
    for next in neighbors(node, width) {
      if !visited.contains(next) {
        visited.add(next)
        distance[next] = distance[node] + 1L
        pending.push_back(next)
      }
    }
  }
  (total, visited.length())
}

///|
fn main {
  let mut weighted = 0L
  let mut unweighted = 0L
  let mut visited = 0
  for round in 0..<30 {
    let width = 100 + round % 3
    let (route_total, route_visited) = dijkstra(width)
    let (breadth_total, breadth_visited) = breadth_first(width)
    weighted = weighted + route_total
    unweighted = unweighted + breadth_total
    visited = visited + route_visited + breadth_visited
  }
  println("\{weighted} \{unweighted} \{visited}")
}
