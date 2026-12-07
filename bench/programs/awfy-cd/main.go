// Copyright (c) 2001-2010, Purdue University. All rights reserved.
// Copyright (C) 2015 Apple Inc. All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//  * Redistributions of source code must retain the above copyright
//    notice, this list of conditions and the following disclaimer.
//  * Redistributions in binary form must reproduce the above copyright
//    notice, this list of conditions and the following disclaimer in the
//    documentation and/or other materials provided with the distribution.
//  * Neither the name of the Purdue University nor the
//    names of its contributors may be used to endorse or promote products
//    derived from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND
// ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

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

// Authored port of AWFY JavaScript CD and SOM Vector.
// Source: https://github.com/smarr/are-we-fast-yet
// Revision: 715573ac44d59a449eea593ceb3709fcb6b0cbf1.
// Changes: native types/ownership, fixed 200-frame wrapper, argv aircraft count.

package main

import (
	"fmt"
	"math"
	"os"
	"strconv"
)

// SOM's fixed-storage vector: initial capacity 10, doubled by explicit copying.
type SOMVector[T any] struct {
	storage           []T
	firstIdx, lastIdx int
}

func (v *SOMVector[T]) append(x T) {
	if v.storage == nil {
		v.storage = make([]T, 10)
	} else if v.lastIdx >= len(v.storage) {
		next := make([]T, len(v.storage)*2)
		copy(next, v.storage)
		v.storage = next
	}
	v.storage[v.lastIdx] = x
	v.lastIdx++
}
func (v *SOMVector[T]) at(i int) T { return v.storage[i] }
func (v *SOMVector[T]) size() int  { return v.lastIdx - v.firstIdx }
func (v *SOMVector[T]) forEach(f func(T)) {
	for i := v.firstIdx; i < v.lastIdx; i++ {
		f(v.storage[i])
	}
}

type comparableKey[K any] interface{ compareTo(K) int }
type node[K comparableKey[K], V any] struct {
	key                 K
	value               V
	left, right, parent *node[K, V]
	red                 bool
}
type RedBlackTree[K comparableKey[K], V any] struct{ root *node[K, V] }

func minimum[K comparableKey[K], V any](x *node[K, V]) *node[K, V] {
	for x.left != nil {
		x = x.left
	}
	return x
}
func successor[K comparableKey[K], V any](x *node[K, V]) *node[K, V] {
	if x.right != nil {
		return minimum(x.right)
	}
	y := x.parent
	for y != nil && x == y.right {
		x = y
		y = y.parent
	}
	return y
}
func (t *RedBlackTree[K, V]) findNode(key K) *node[K, V] {
	for x := t.root; x != nil; {
		c := key.compareTo(x.key)
		if c == 0 {
			return x
		}
		if c < 0 {
			x = x.left
		} else {
			x = x.right
		}
	}
	return nil
}
func (t *RedBlackTree[K, V]) get(key K) (V, bool) {
	x := t.findNode(key)
	if x != nil {
		return x.value, true
	}
	var zero V
	return zero, false
}
func (t *RedBlackTree[K, V]) forEach(f func(K, V)) {
	if t.root == nil {
		return
	}
	for x := minimum(t.root); x != nil; x = successor(x) {
		f(x.key, x.value)
	}
}
func (t *RedBlackTree[K, V]) leftRotate(x *node[K, V]) {
	y := x.right
	x.right = y.left
	if y.left != nil {
		y.left.parent = x
	}
	y.parent = x.parent
	if x.parent == nil {
		t.root = y
	} else if x == x.parent.left {
		x.parent.left = y
	} else {
		x.parent.right = y
	}
	y.left = x
	x.parent = y
}
func (t *RedBlackTree[K, V]) rightRotate(y *node[K, V]) {
	x := y.left
	y.left = x.right
	if x.right != nil {
		x.right.parent = y
	}
	x.parent = y.parent
	if y.parent == nil {
		t.root = x
	} else if y == y.parent.left {
		y.parent.left = x
	} else {
		y.parent.right = x
	}
	x.right = y
	y.parent = x
}
func (t *RedBlackTree[K, V]) put(key K, value V) (V, bool) {
	var y *node[K, V]
	x := t.root
	for x != nil {
		y = x
		c := key.compareTo(x.key)
		if c < 0 {
			x = x.left
		} else if c > 0 {
			x = x.right
		} else {
			old := x.value
			x.value = value
			return old, true
		}
	}
	z := &node[K, V]{key: key, value: value, parent: y, red: true}
	if y == nil {
		t.root = z
	} else if key.compareTo(y.key) < 0 {
		y.left = z
	} else {
		y.right = z
	}
	x = z
	for x != t.root && x.parent.red {
		if x.parent == x.parent.parent.left {
			y = x.parent.parent.right
			if y != nil && y.red {
				x.parent.red = false
				y.red = false
				x.parent.parent.red = true
				x = x.parent.parent
			} else {
				if x == x.parent.right {
					x = x.parent
					t.leftRotate(x)
				}
				x.parent.red = false
				x.parent.parent.red = true
				t.rightRotate(x.parent.parent)
			}
		} else {
			y = x.parent.parent.left
			if y != nil && y.red {
				x.parent.red = false
				y.red = false
				x.parent.parent.red = true
				x = x.parent.parent
			} else {
				if x == x.parent.left {
					x = x.parent
					t.rightRotate(x)
				}
				x.parent.red = false
				x.parent.parent.red = true
				t.leftRotate(x.parent.parent)
			}
		}
	}
	t.root.red = false
	var zero V
	return zero, false
}
func black[K comparableKey[K], V any](x *node[K, V]) bool { return x == nil || !x.red }
func (t *RedBlackTree[K, V]) removeFixup(x, p *node[K, V]) {
	for x != t.root && black(x) {
		if x == p.left {
			w := p.right
			if w.red {
				w.red = false
				p.red = true
				t.leftRotate(p)
				w = p.right
			}
			if black(w.left) && black(w.right) {
				w.red = true
				x = p
				p = x.parent
			} else {
				if black(w.right) {
					w.left.red = false
					w.red = true
					t.rightRotate(w)
					w = p.right
				}
				w.red = p.red
				p.red = false
				if w.right != nil {
					w.right.red = false
				}
				t.leftRotate(p)
				x = t.root
				p = x.parent
			}
		} else {
			w := p.left
			if w.red {
				w.red = false
				p.red = true
				t.rightRotate(p)
				w = p.left
			}
			if black(w.right) && black(w.left) {
				w.red = true
				x = p
				p = x.parent
			} else {
				if black(w.left) {
					w.right.red = false
					w.red = true
					t.leftRotate(w)
					w = p.left
				}
				w.red = p.red
				p.red = false
				if w.left != nil {
					w.left.red = false
				}
				t.rightRotate(p)
				x = t.root
				p = x.parent
			}
		}
	}
	if x != nil {
		x.red = false
	}
}
func (t *RedBlackTree[K, V]) remove(key K) (V, bool) {
	z := t.findNode(key)
	if z == nil {
		var zero V
		return zero, false
	}
	y := z
	if z.left != nil && z.right != nil {
		y = successor(z)
	}
	x := y.right
	if y.left != nil {
		x = y.left
	}
	p := y.parent
	if x != nil {
		x.parent = y.parent
		p = x.parent
	}
	if y.parent == nil {
		t.root = x
	} else if y == y.parent.left {
		y.parent.left = x
	} else {
		y.parent.right = x
	}
	if y != z {
		if !y.red {
			t.removeFixup(x, p)
		}
		y.parent = z.parent
		y.red = z.red
		y.left = z.left
		y.right = z.right
		if z.left != nil {
			z.left.parent = y
		}
		if z.right != nil {
			z.right.parent = y
		}
		if z.parent != nil {
			if z.parent.left == z {
				z.parent.left = y
			} else {
				z.parent.right = y
			}
		} else {
			t.root = y
		}
	} else if !y.red {
		t.removeFixup(x, p)
	}
	return z.value, true
}

type Vector2D struct{ x, y float64 }

func (a Vector2D) plus(b Vector2D) Vector2D  { return Vector2D{a.x + b.x, a.y + b.y} }
func (a Vector2D) minus(b Vector2D) Vector2D { return Vector2D{a.x - b.x, a.y - b.y} }
func compareNumbers(a, b float64) int {
	if a == b {
		return 0
	}
	if a < b {
		return -1
	}
	if a > b {
		return 1
	}
	if a == a {
		return 1
	}
	return -1
}
func (a Vector2D) compareTo(b Vector2D) int {
	c := compareNumbers(a.x, b.x)
	if c != 0 {
		return c
	}
	return compareNumbers(a.y, b.y)
}

type CallSign int

func (a CallSign) compareTo(b CallSign) int {
	if a == b {
		return 0
	}
	if a < b {
		return -1
	}
	return 1
}

type Vector3D struct{ x, y, z float64 }

func (a Vector3D) plus(b Vector3D) Vector3D  { return Vector3D{a.x + b.x, a.y + b.y, a.z + b.z} }
func (a Vector3D) minus(b Vector3D) Vector3D { return Vector3D{a.x - b.x, a.y - b.y, a.z - b.z} }
func (a Vector3D) dot(b Vector3D) float64    { return a.x*b.x + a.y*b.y + a.z*b.z }
func (a Vector3D) squaredMagnitude() float64 { return a.dot(a) }
func (a Vector3D) magnitude() float64        { return math.Sqrt(a.squaredMagnitude()) }
func (a Vector3D) times(n float64) Vector3D  { return Vector3D{a.x * n, a.y * n, a.z * n} }

type Motion struct {
	callsign       CallSign
	posOne, posTwo Vector3D
}
type Collision struct {
	aircraftA, aircraftB CallSign
	position             Vector3D
}
type Aircraft struct {
	callsign CallSign
	position Vector3D
}

const minX, minY, minZ = 0.0, 0.0, 0.0
const maxX, maxY, maxZ = 1000.0, 1000.0, 10.0
const proximityRadius, goodVoxelSize = 1.0, 2.0

func isInVoxel(voxel Vector2D, motion *Motion) bool {
	if voxel.x > maxX || voxel.x < minX || voxel.y > maxY || voxel.y < minY {
		return false
	}
	init, fin := motion.posOne, motion.posTwo
	vs, r := goodVoxelSize, proximityRadius/2
	vx, x0, xv := voxel.x, init.x, fin.x-init.x
	vy, y0, yv := voxel.y, init.y, fin.y-init.y
	lowX, highX := (vx-r-x0)/xv, (vx+vs+r-x0)/xv
	if xv < 0 {
		lowX, highX = highX, lowX
	}
	lowY, highY := (vy-r-y0)/yv, (vy+vs+r-y0)/yv
	if yv < 0 {
		lowY, highY = highY, lowY
	}
	return ((xv == 0 && vx <= x0+r && x0-r <= vx+vs) || ((lowX <= 1 && 1 <= highX) || (lowX <= 0 && 0 <= highX) || (0 <= lowX && highX <= 1))) &&
		((yv == 0 && vy <= y0+r && y0-r <= vy+vs) || ((lowY <= 1 && 1 <= highY) || (lowY <= 0 && 0 <= highY) || (0 <= lowY && highY <= 1))) &&
		(xv == 0 || yv == 0 || (lowY <= highX && highX <= highY) || (lowY <= lowX && lowX <= highY) || (lowX <= lowY && highY <= highX))
}
func putIntoMap(voxelMap *RedBlackTree[Vector2D, *SOMVector[*Motion]], voxel Vector2D, motion *Motion) {
	vec, ok := voxelMap.get(voxel)
	if !ok {
		vec = &SOMVector[*Motion]{}
		voxelMap.put(voxel, vec)
	}
	vec.append(motion)
}

var horizontal = Vector2D{goodVoxelSize, 0}
var vertical = Vector2D{0, goodVoxelSize}

// Across the fixed 200 frames, dx < 0.11 and |dy| < 0.21, independently
// of aircraft count. Candidate voxel-origin intervals have length at most
// 2 + 1 + 0.21 < 3.3 < 4 on a grid of spacing 2: at most two origins per
// axis, four passing voxels. Each is marked once. Recursive depth is at most
// five (including a rejecting/seen child), with at most 1 + 8*4 = 33 calls.
func recurse(voxelMap *RedBlackTree[Vector2D, *SOMVector[*Motion]], seen *RedBlackTree[Vector2D, bool], nextVoxel Vector2D, motion *Motion) {
	if !isInVoxel(nextVoxel, motion) {
		return
	}
	if _, visited := seen.put(nextVoxel, true); visited {
		return
	}
	putIntoMap(voxelMap, nextVoxel, motion)
	recurse(voxelMap, seen, nextVoxel.minus(horizontal), motion)
	recurse(voxelMap, seen, nextVoxel.plus(horizontal), motion)
	recurse(voxelMap, seen, nextVoxel.minus(vertical), motion)
	recurse(voxelMap, seen, nextVoxel.plus(vertical), motion)
	recurse(voxelMap, seen, nextVoxel.minus(horizontal).minus(vertical), motion)
	recurse(voxelMap, seen, nextVoxel.minus(horizontal).plus(vertical), motion)
	recurse(voxelMap, seen, nextVoxel.plus(horizontal).minus(vertical), motion)
	recurse(voxelMap, seen, nextVoxel.plus(horizontal).plus(vertical), motion)
}
func voxelHash(position Vector3D) Vector2D {
	result := Vector2D{goodVoxelSize * float64(int32(position.x/goodVoxelSize)), goodVoxelSize * float64(int32(position.y/goodVoxelSize))}
	if position.x < 0 {
		result.x -= goodVoxelSize
	}
	if position.y < 0 {
		result.y -= goodVoxelSize
	}
	return result
}
func drawMotionOnVoxelMap(voxelMap *RedBlackTree[Vector2D, *SOMVector[*Motion]], motion *Motion) {
	seen := RedBlackTree[Vector2D, bool]{}
	recurse(voxelMap, &seen, voxelHash(motion.posOne), motion)
}
func reduceCollisionSet(motions *SOMVector[*Motion]) *SOMVector[*SOMVector[*Motion]] {
	voxelMap := RedBlackTree[Vector2D, *SOMVector[*Motion]]{}
	motions.forEach(func(m *Motion) { drawMotionOnVoxelMap(&voxelMap, m) })
	result := &SOMVector[*SOMVector[*Motion]]{}
	voxelMap.forEach(func(_ Vector2D, v *SOMVector[*Motion]) {
		if v.size() > 1 {
			result.append(v)
		}
	})
	return result
}
func (m *Motion) delta() Vector3D { return m.posTwo.minus(m.posOne) }
func (m *Motion) findIntersection(other *Motion) *Vector3D {
	init1, init2 := m.posOne, other.posOne
	vec1, vec2 := m.delta(), other.delta()
	radius := proximityRadius
	a := vec2.minus(vec1).squaredMagnitude()
	if a != 0 {
		b := 2 * init1.minus(init2).dot(vec1.minus(vec2))
		c := -radius*radius + init2.minus(init1).squaredMagnitude()
		discr := b*b - 4*a*c
		if discr < 0 {
			return nil
		}
		v1, v2 := (-b-math.Sqrt(discr))/(2*a), (-b+math.Sqrt(discr))/(2*a)
		if v1 <= v2 && ((v1 <= 1 && 1 <= v2) || (v1 <= 0 && 0 <= v2) || (0 <= v1 && v2 <= 1)) {
			v := v1
			if v1 <= 0 {
				v = 0
			}
			result1, result2 := init1.plus(vec1.times(v)), init2.plus(vec2.times(v))
			result := result1.plus(result2).times(0.5)
			if result.x >= minX && result.x <= maxX && result.y >= minY && result.y <= maxY && result.z >= minZ && result.z <= maxZ {
				return &result
			}
		}
		return nil
	}
	dist := init2.minus(init1).magnitude()
	if dist <= radius {
		result := init1.plus(init2).times(0.5)
		return &result
	}
	return nil
}

type CollisionDetector struct {
	state RedBlackTree[CallSign, Vector3D]
}

func (d *CollisionDetector) handleNewFrame(frame *SOMVector[Aircraft]) *SOMVector[Collision] {
	motions := SOMVector[*Motion]{}
	seen := RedBlackTree[CallSign, bool]{}
	frame.forEach(func(aircraft Aircraft) {
		old, ok := d.state.put(aircraft.callsign, aircraft.position)
		if !ok {
			old = aircraft.position
		}
		seen.put(aircraft.callsign, true)
		motions.append(&Motion{aircraft.callsign, old, aircraft.position})
	})
	toRemove := SOMVector[CallSign]{}
	d.state.forEach(func(k CallSign, _ Vector3D) {
		if _, ok := seen.get(k); !ok {
			toRemove.append(k)
		}
	})
	toRemove.forEach(func(k CallSign) { d.state.remove(k) })
	allReduced := reduceCollisionSet(&motions)
	collisions := &SOMVector[Collision]{}
	allReduced.forEach(func(reduced *SOMVector[*Motion]) {
		for i := 0; i < reduced.size(); i++ {
			m1 := reduced.at(i)
			for j := i + 1; j < reduced.size(); j++ {
				m2 := reduced.at(j)
				if p := m1.findIntersection(m2); p != nil {
					collisions.append(Collision{m1.callsign, m2.callsign, *p})
				}
			}
		}
	})
	return collisions
}

type Simulator struct{ aircraft SOMVector[CallSign] }

func newSimulator(n int) *Simulator {
	s := &Simulator{}
	for i := 0; i < n; i++ {
		s.aircraft.append(CallSign(i))
	}
	return s
}
func (s *Simulator) simulate(time float64) *SOMVector[Aircraft] {
	frame := &SOMVector[Aircraft]{}
	for i := 0; i < s.aircraft.size(); i += 2 {
		frame.append(Aircraft{s.aircraft.at(i), Vector3D{time, math.Cos(time)*2 + float64(i)*3, 10}})
		frame.append(Aircraft{s.aircraft.at(i + 1), Vector3D{time, math.Sin(time)*2 + float64(i)*3, 10}})
	}
	return frame
}
func cd(n int) int {
	simulator := newSimulator(n)
	detector := CollisionDetector{}
	total := 0
	for i := 0; i < 200; i++ {
		total += detector.handleNewFrame(simulator.simulate(float64(i) / 10)).size()
	}
	return total
}
func expected(n int) int {
	switch n {
	case 2:
		return 42
	case 10:
		return 390
	case 100:
		return 4305
	case 200:
		return 8655
	case 250:
		return 10830
	case 500, 1000:
		return 14484
	default:
		panic("no AWFY verification result for aircraft count")
	}
}
func main() {
	n := 1000
	if len(os.Args) > 1 {
		v, e := strconv.Atoi(os.Args[1])
		if e != nil {
			panic(e)
		}
		n = v
	}
	want := expected(n)
	got := cd(n)
	if got != want {
		panic(fmt.Sprintf("CD: got %d, expected %d", got, want))
	}
	fmt.Println(got)
}
