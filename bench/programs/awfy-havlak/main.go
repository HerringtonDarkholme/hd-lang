// @ts-check
// Adapted based on SOM and Java benchmark.
//  Copyright 2011 Google Inc.
//
//      Licensed under the Apache License, Version 2.0 (the "License");
//  you may not use this file except in compliance with the License.
//      You may obtain a copy of the License at
//
//  http://www.apache.org/licenses/LICENSE-2.0
//
//  Unless required by applicable law or agreed to in writing, software
//  distributed under the License is distributed on an "AS IS" BASIS,
//      WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//      See the License for the specific language governing permissions and
//          limitations under the License.

// @ts-check
// This code is derived from the SOM benchmarks, see AUTHORS.md file.
//
// Copyright (c) 2015-2016 Stefan Marr <git@stefan-marr.de>
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the 'Software'), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED 'AS IS', WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
// THE SOFTWARE.

// Port of AWFY JavaScript havlak.js and SOM Vector/Set/IdentityDictionary,
// revision 715573ac44d59a449eea593ceb3709fcb6b0cbf1.
// Copyright 2011 Google Inc. Licensed under Apache-2.0; see LICENSE.
// SOM support Copyright (c) 2015-2016 Stefan Marr, MIT; see LICENSE.
package main

import (
	"fmt"
	"os"
	"strconv"
)

// SOM uses allocated capacity separately from the live first/last indices.
type Vector[T comparable] struct {
	storage     []T
	first, last int
}

func vector[T comparable](capacity int) *Vector[T] {
	v := &Vector[T]{}
	if capacity > 0 {
		v.storage = make([]T, capacity)
	}
	return v
}
func (v *Vector[T]) at(i int) T {
	if i >= len(v.storage) {
		var zero T
		return zero
	}
	return v.storage[i]
}
func (v *Vector[T]) atPut(i int, value T) {
	if len(v.storage) == 0 {
		n := i + 1
		if n < 10 {
			n = 10
		}
		v.storage = make([]T, n)
	} else if i >= len(v.storage) {
		n := len(v.storage)
		for n <= i {
			n *= 2
		}
		s := make([]T, n)
		copy(s, v.storage)
		v.storage = s
	}
	v.storage[i] = value
	if v.last < i+1 {
		v.last = i + 1
	}
}
func (v *Vector[T]) append(value T) {
	if len(v.storage) == 0 {
		v.storage = make([]T, 10)
	} else if v.last >= len(v.storage) {
		s := make([]T, len(v.storage)*2)
		copy(s, v.storage)
		v.storage = s
	}
	v.storage[v.last] = value
	v.last++
}
func (v *Vector[T]) size() int { return v.last - v.first }
func (v *Vector[T]) each(f func(T)) {
	for i := v.first; i < v.last; i++ {
		f(v.storage[i])
	}
}
func (v *Vector[T]) has(value T) bool {
	for i := v.first; i < v.last; i++ {
		if v.storage[i] == value {
			return true
		}
	}
	return false
}
func (v *Vector[T]) removeFirst() T {
	if v.first == v.last {
		var zero T
		return zero
	}
	v.first++
	return v.storage[v.first-1]
}
func (v *Vector[T]) removeAll() {
	v.first = 0
	v.last = 0
	if len(v.storage) > 0 {
		v.storage = make([]T, len(v.storage))
	}
}

type Set[T comparable] struct{ items *Vector[T] }

func set[T comparable]() *Set[T] { return &Set[T]{vector[T](10)} }
func (s *Set[T]) add(value T) {
	if !s.items.has(value) {
		s.items.append(value)
	}
}

type BasicBlock struct {
	name              int
	inEdges, outEdges *Vector[*BasicBlock]
}
type BasicBlockEdge struct{ from, to *BasicBlock }
type CFG struct {
	start  *BasicBlock
	blocks *Vector[*BasicBlock]
	edges  *Vector[*BasicBlockEdge]
}

func cfg() *CFG { return &CFG{blocks: vector[*BasicBlock](0), edges: vector[*BasicBlockEdge](0)} }
func (c *CFG) createNode(name int) *BasicBlock {
	n := c.blocks.at(name)
	if n == nil {
		n = &BasicBlock{name, vector[*BasicBlock](2), vector[*BasicBlock](2)}
		c.blocks.atPut(name, n)
	}
	if c.blocks.size() == 1 {
		c.start = n
	}
	return n
}
func (c *CFG) edge(from, to int) {
	f, t := c.createNode(from), c.createNode(to)
	f.outEdges.append(t)
	t.inEdges.append(f)
	c.edges.append(&BasicBlockEdge{f, t})
}

type Entry struct {
	hash  uint32
	key   *BasicBlock
	value int
	next  *Entry
}
type IdentityDictionary struct {
	buckets []*Entry
	size    int
}

func dictionary() *IdentityDictionary { return &IdentityDictionary{buckets: make([]*Entry, 16)} }
func hash(key *BasicBlock) uint32 {
	if key == nil {
		return 0
	}
	h := uint32(key.name)
	return h ^ (h >> 16)
}
func (d *IdentityDictionary) at(key *BasicBlock) int {
	h := hash(key)
	for e := d.buckets[int(h)&(len(d.buckets)-1)]; e != nil; e = e.next {
		if e.hash == h && e.key == key {
			return e.value
		}
	}
	return 0
}
func (d *IdentityDictionary) atPut(key *BasicBlock, value int) {
	h := hash(key)
	i := int(h) & (len(d.buckets) - 1)
	head := d.buckets[i]
	if head == nil {
		d.buckets[i] = &Entry{h, key, value, nil}
		d.size++
	} else {
		for e := head; ; e = e.next {
			if e.hash == h && e.key == key {
				e.value = value
				break
			}
			if e.next == nil {
				e.next = &Entry{h, key, value, nil}
				d.size++
				break
			}
		}
	}
	if d.size > len(d.buckets) {
		d.resize()
	}
}
func (d *IdentityDictionary) resize() {
	old := d.buckets
	d.buckets = make([]*Entry, len(old)*2)
	for i, current := range old {
		if current == nil {
			continue
		}
		old[i] = nil
		if current.next == nil {
			d.buckets[int(current.hash)&(len(d.buckets)-1)] = current
			continue
		}
		var loHead, loTail, hiHead, hiTail *Entry
		for current != nil {
			if int(current.hash)&len(old) == 0 {
				if loTail == nil {
					loHead = current
				} else {
					loTail.next = current
				}
				loTail = current
			} else {
				if hiTail == nil {
					hiHead = current
				} else {
					hiTail.next = current
				}
				hiTail = current
			}
			current = current.next
		}
		if loTail != nil {
			loTail.next = nil
			d.buckets[i] = loHead
		}
		if hiTail != nil {
			hiTail.next = nil
			d.buckets[i+len(old)] = hiHead
		}
	}
}
func (d *IdentityDictionary) removeAll() { d.buckets = make([]*Entry, len(d.buckets)); d.size = 0 }

type SimpleLoop struct {
	reducible               bool
	parent                  *SimpleLoop
	root                    bool
	nesting, depth, counter int
	blocks                  *Set[*BasicBlock]
	children                *Set[*SimpleLoop]
	header                  *BasicBlock
}

func loop(bb *BasicBlock, reducible bool) *SimpleLoop {
	l := &SimpleLoop{reducible: reducible, blocks: set[*BasicBlock](), children: set[*SimpleLoop](), header: bb}
	if bb != nil {
		l.blocks.add(bb)
	}
	return l
}
func (l *SimpleLoop) setParent(parent *SimpleLoop) { l.parent = parent; parent.children.add(l) }
func (l *SimpleLoop) setNesting(n int) {
	l.nesting = n
	if n == 0 {
		l.root = true
	}
}

type LSG struct {
	counter int
	loops   *Vector[*SimpleLoop]
	root    *SimpleLoop
}

func lsg() *LSG {
	root := loop(nil, true)
	root.setNesting(0)
	root.counter = 0
	ls := &LSG{1, vector[*SimpleLoop](0), root}
	ls.loops.append(root)
	return ls
}
func (l *LSG) create(bb *BasicBlock, reducible bool) *SimpleLoop {
	n := loop(bb, reducible)
	n.counter = l.counter
	l.counter++
	l.loops.append(n)
	return n
}
func (l *LSG) calculateNesting() {
	l.loops.each(func(n *SimpleLoop) {
		if !n.root && n.parent == nil {
			n.setParent(l.root)
		}
	})
	l.calculateNestingRec(l.root, 0)
}

// The published fixed CFG contains 5213 nodes; no input-dependent graph is read.
func (l *LSG) calculateNestingRec(n *SimpleLoop, depth int) {
	n.depth = depth
	n.children.items.each(func(child *SimpleLoop) {
		l.calculateNestingRec(child, depth+1)
		if n.nesting < 1+child.nesting {
			n.setNesting(1 + child.nesting)
		}
	})
}

type UnionFindNode struct {
	parent *UnionFindNode
	bb     *BasicBlock
	dfs    int
	loop   *SimpleLoop
}

func (n *UnionFindNode) init(bb *BasicBlock, dfs int) {
	n.parent = n
	n.bb = bb
	n.dfs = dfs
	n.loop = nil
}
func (n *UnionFindNode) findSet() *UnionFindNode {
	list := vector[*UnionFindNode](0)
	node := n
	for node != node.parent {
		if node.parent != node.parent.parent {
			list.append(node)
		}
		node = node.parent
	}
	// Read the starting receiver's current parent on every iteration, as JS does.
	list.each(func(iter *UnionFindNode) { iter.parent = n.parent })
	return node
}

const unvisited = 2147483647
const maxNonBackPreds = 32 * 1024 // Published Havlak safeguard, not a new port limit.
const (
	nonHeader = iota
	dead
	reducible
	irreducible
	selfLoop
)

type Finder struct {
	nonBack            *Vector[*Set[int]]
	back               *Vector[*Vector[int]]
	number             *IdentityDictionary
	maxSize            int
	header, kind, last []int
	nodes              []*UnionFindNode
	cfg                *CFG
	lsg                *LSG
}

func finder(c *CFG, l *LSG) *Finder {
	return &Finder{nonBack: vector[*Set[int]](0), back: vector[*Vector[int]](0), number: dictionary(), cfg: c, lsg: l}
}
func (f *Finder) ancestor(w, v int) bool { return w <= v && v <= f.last[w] }
func (f *Finder) dfs(currentNode *BasicBlock, current int) int {
	f.nodes[current].init(currentNode, current)
	f.number.atPut(currentNode, current)
	lastID := current
	for i := 0; i < currentNode.outEdges.size(); i++ {
		target := currentNode.outEdges.at(i)
		if f.number.at(target) == unvisited {
			lastID = f.dfs(target, lastID+1)
		}
	}
	f.last[current] = lastID
	return lastID
}
func (f *Finder) initAll() {
	f.cfg.blocks.each(func(bb *BasicBlock) { f.number.atPut(bb, unvisited) })
	f.dfs(f.cfg.start, 0)
}
func (f *Finder) identifyEdges(size int) {
	for w := 0; w < size; w++ {
		f.header[w] = 0
		f.kind[w] = nonHeader
		nodeW := f.nodes[w].bb
		if nodeW == nil {
			f.kind[w] = dead
		} else {
			f.processEdges(nodeW, w)
		}
	}
}
func (f *Finder) processEdges(nodeW *BasicBlock, w int) {
	if nodeW.inEdges.size() > 0 {
		nodeW.inEdges.each(func(nodeV *BasicBlock) {
			v := f.number.at(nodeV)
			if v != unvisited {
				if f.ancestor(w, v) {
					f.back.at(w).append(v)
				} else {
					f.nonBack.at(w).add(v)
				}
			}
		})
	}
}
func (f *Finder) findLoops() {
	if f.cfg.start == nil {
		return
	}
	size := f.cfg.blocks.size()
	f.nonBack.removeAll()
	f.back.removeAll()
	f.number.removeAll()
	if size > f.maxSize {
		f.header = make([]int, size)
		f.kind = make([]int, size)
		f.last = make([]int, size)
		f.nodes = make([]*UnionFindNode, size)
		f.maxSize = size
	}
	for i := 0; i < size; i++ {
		f.nonBack.append(set[int]())
		f.back.append(vector[int](0))
		f.nodes[i] = &UnionFindNode{}
	}
	f.initAll()
	f.identifyEdges(size)
	f.header[0] = 0
	for w := size - 1; w >= 0; w-- {
		pool := vector[*UnionFindNode](0)
		nodeW := f.nodes[w].bb
		if nodeW == nil {
			continue
		}
		f.stepD(w, pool)
		work := vector[*UnionFindNode](0)
		pool.each(func(n *UnionFindNode) { work.append(n) })
		if pool.size() != 0 {
			f.kind[w] = reducible
		}
		for work.size() != 0 {
			x := work.removeFirst()
			if f.nonBack.at(x.dfs).items.size() > maxNonBackPreds {
				return
			}
			f.stepE(w, pool, work, x)
		}
		if pool.size() > 0 || f.kind[w] == selfLoop {
			l := f.lsg.create(nodeW, f.kind[w] != irreducible)
			f.setLoopAttributes(w, pool, l)
		}
	}
}
func (f *Finder) stepE(w int, pool, work *Vector[*UnionFindNode], x *UnionFindNode) {
	f.nonBack.at(x.dfs).items.each(func(iter int) {
		ydash := f.nodes[iter].findSet()
		if !f.ancestor(w, ydash.dfs) {
			f.kind[w] = irreducible
			f.nonBack.at(w).add(ydash.dfs)
		} else if ydash.dfs != w && !pool.has(ydash) {
			work.append(ydash)
			pool.append(ydash)
		}
	})
}
func (f *Finder) setLoopAttributes(w int, pool *Vector[*UnionFindNode], l *SimpleLoop) {
	f.nodes[w].loop = l
	pool.each(func(node *UnionFindNode) {
		f.header[node.dfs] = w
		node.parent = f.nodes[w]
		if node.loop != nil {
			node.loop.setParent(l)
		} else {
			l.blocks.add(node.bb)
		}
	})
}
func (f *Finder) stepD(w int, pool *Vector[*UnionFindNode]) {
	f.back.at(w).each(func(v int) {
		if v != w {
			pool.append(f.nodes[v].findSet())
		} else {
			f.kind[w] = selfLoop
		}
	})
}

type App struct {
	cfg *CFG
	lsg *LSG
}

func app() *App { a := &App{cfg(), lsg()}; a.cfg.createNode(0); return a }
func (a *App) diamond(start int) int {
	a.cfg.edge(start, start+1)
	a.cfg.edge(start, start+2)
	a.cfg.edge(start+1, start+3)
	a.cfg.edge(start+2, start+3)
	return start + 3
}
func (a *App) straight(start, n int) int {
	for i := 0; i < n; i++ {
		a.cfg.edge(start+i, start+i+1)
	}
	return start + n
}
func (a *App) baseLoop(from int) int {
	header := a.straight(from, 1)
	diamond1 := a.diamond(header)
	d11 := a.straight(diamond1, 1)
	diamond2 := a.diamond(d11)
	footer := a.straight(diamond2, 1)
	a.cfg.edge(diamond2, d11)
	a.cfg.edge(diamond1, header)
	a.cfg.edge(footer, from)
	footer = a.straight(footer, 1)
	return footer
}
func (a *App) constructSimple() {
	a.cfg.createNode(0)
	a.baseLoop(0)
	a.cfg.createNode(1)
	a.cfg.edge(0, 2)
}
func (a *App) construct(par, ppar, pppar int) {
	n := 2
	for p := 0; p < par; p++ {
		a.cfg.createNode(n + 1)
		a.cfg.edge(2, n+1)
		n++
		for i := 0; i < ppar; i++ {
			top := n
			n = a.straight(n, 1)
			for j := 0; j < pppar; j++ {
				n = a.baseLoop(n)
			}
			bottom := a.straight(n, 1)
			a.cfg.edge(n, top)
			n = bottom
		}
		a.cfg.edge(n, 1)
	}
}
func (a *App) main(dummy, iterations, par, ppar, pppar int) (int, int) {
	a.constructSimple()
	for i := 0; i < dummy; i++ {
		finder(a.cfg, a.lsg).findLoops()
	}
	a.construct(par, ppar, pppar)
	finder(a.cfg, a.lsg).findLoops()
	for i := 0; i < iterations; i++ {
		finder(a.cfg, lsg()).findLoops()
	}
	a.lsg.calculateNesting()
	return a.lsg.loops.size(), a.cfg.blocks.size()
}
func main() {
	inner := 1
	if len(os.Args) > 1 {
		n, err := strconv.Atoi(os.Args[1])
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			os.Exit(1)
		}
		inner = n
	}
	loops, nodes := app().main(inner, 50, 10, 10, 5)
	fmt.Println(loops)
	fmt.Println(nodes)
}
