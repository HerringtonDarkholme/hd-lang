// Weighted grid routing: heap Dijkstra, deque breadth-first search, and set
// visitation.
//
// Ported from main.hd: the same grid, neighbor order and searches. The heap
// is std's container/heap over a slice of entries, a binary heap as hd's;
// the deque a ring buffer that doubles when full, as hd's Deque; the set a
// map with empty values, as hd's Set is a map. neighbors returns a new
// slice per call, as main.hd's does.
package main

import (
	"container/heap"
	"fmt"
)

func neighbors(node, width int) []int {
	var result []int
	if node%width > 0 {
		result = append(result, node-1)
	}
	if node%width+1 < width {
		result = append(result, node+1)
	}
	if node >= width {
		result = append(result, node-width)
	}
	if node+width < width*width {
		result = append(result, node+width)
	}
	return result
}

type entry struct {
	weight int64
	node   int
}

// entries is a max-heap of (weight, node) pairs, ordered as hd's tuples.
type entries []entry

func (h entries) Len() int { return len(h) }
func (h entries) Less(i, j int) bool {
	return h[i].weight > h[j].weight || (h[i].weight == h[j].weight && h[i].node > h[j].node)
}
func (h entries) Swap(i, j int) { h[i], h[j] = h[j], h[i] }
func (h *entries) Push(x any)   { *h = append(*h, x.(entry)) }
func (h *entries) Pop() any {
	old := *h
	last := old[len(old)-1]
	*h = old[:len(old)-1]
	return last
}

// deque is a ring buffer: count elements from head on, wrapping at the end.
type deque struct {
	slots       []int
	head, count int
}

func (d *deque) pushBack(value int) {
	if d.count == len(d.slots) {
		grown := make([]int, max(4, 2*len(d.slots)))
		for i := 0; i < d.count; i++ {
			grown[i] = d.slots[(d.head+i)%len(d.slots)]
		}
		d.slots, d.head = grown, 0
	}
	d.slots[(d.head+d.count)%len(d.slots)] = value
	d.count++
}

func (d *deque) popFront() int {
	value := d.slots[d.head]
	d.head = (d.head + 1) % len(d.slots)
	d.count--
	return value
}

func dijkstra(width int) (int64, int) {
	distance := make([]int64, width*width)
	for i := range distance {
		distance[i] = 1000000000
	}
	distance[0] = 0
	pending := &entries{{0, 0}}
	visited := map[int]struct{}{}
	var total int64
	for pending.Len() > 0 {
		e := heap.Pop(pending).(entry)
		node := e.node
		if _, seen := visited[node]; seen {
			continue
		}
		visited[node] = struct{}{}
		total -= e.weight
		for _, next := range neighbors(node, width) {
			cost := distance[node] + 1 + int64((node*17+next*31)%9)
			if cost < distance[next] {
				distance[next] = cost
				heap.Push(pending, entry{-cost, next})
			}
		}
	}
	return total, len(visited)
}

func breadthFirst(width int) (int64, int) {
	distance := make([]int64, width*width)
	pending := &deque{}
	pending.pushBack(0)
	visited := map[int]struct{}{0: {}}
	var total int64
	for pending.count > 0 {
		node := pending.popFront()
		total += distance[node]
		for _, next := range neighbors(node, width) {
			if _, seen := visited[next]; !seen {
				visited[next] = struct{}{}
				distance[next] = distance[node] + 1
				pending.pushBack(next)
			}
		}
	}
	return total, len(visited)
}

func main() {
	var weighted, unweighted int64
	visited := 0
	for round := 0; round < 30; round++ {
		width := 100 + round%3
		routeTotal, routeVisited := dijkstra(width)
		breadthTotal, breadthVisited := breadthFirst(width)
		weighted += routeTotal
		unweighted += breadthTotal
		visited += routeVisited + breadthVisited
	}
	fmt.Println(weighted, unweighted, visited)
}
