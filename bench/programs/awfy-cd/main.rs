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

use std::cell::RefCell;
use std::ptr;
use std::rc::Rc;

// Fixed-storage SOM vector, not Vec's collection growth policy.
struct SOMVector<T> {
    storage: Vec<Option<T>>,
    first_idx: usize,
    last_idx: usize,
}
impl<T> SOMVector<T> {
    fn new() -> Self {
        Self {
            storage: Vec::new(),
            first_idx: 0,
            last_idx: 0,
        }
    }
    fn append(&mut self, value: T) {
        if self.storage.is_empty() {
            self.storage = (0..10).map(|_| None).collect();
        } else if self.last_idx >= self.storage.len() {
            let mut next: Vec<Option<T>> = (0..self.storage.len() * 2).map(|_| None).collect();
            for (i, slot) in self.storage.iter_mut().enumerate() {
                next[i] = slot.take();
            }
            self.storage = next;
        }
        self.storage[self.last_idx] = Some(value);
        self.last_idx += 1;
    }
    fn at(&self, i: usize) -> &T {
        self.storage[i].as_ref().expect("occupied SOM slot")
    }
    fn size(&self) -> usize {
        self.last_idx - self.first_idx
    }
    fn for_each(&self, mut f: impl FnMut(&T)) {
        for i in self.first_idx..self.last_idx {
            f(self.at(i));
        }
    }
}
trait Compare: Copy {
    fn compare_to(self, other: Self) -> i32;
}
struct Node<K, V> {
    key: K,
    value: V,
    left: *mut Node<K, V>,
    right: *mut Node<K, V>,
    parent: *mut Node<K, V>,
    red: bool,
}
struct RedBlackTree<K: Compare, V> {
    root: *mut Node<K, V>,
    owners: SOMVector<Box<Node<K, V>>>,
}
impl<K: Compare, V> RedBlackTree<K, V> {
    fn new() -> Self {
        Self {
            root: ptr::null_mut(),
            owners: SOMVector::new(),
        }
    }
    // Safety: links point only into individually boxed nodes owned by this tree.
    // Rotations never move boxes; removal unlinks without invalidating a pointer.
    // Dropping the owning SOM vector frees every node without recursive teardown.
    fn minimum(mut x: *mut Node<K, V>) -> *mut Node<K, V> {
        unsafe {
            while !(*x).left.is_null() {
                x = (*x).left;
            }
            x
        }
    }
    fn successor(mut x: *mut Node<K, V>) -> *mut Node<K, V> {
        unsafe {
            if !(*x).right.is_null() {
                return Self::minimum((*x).right);
            }
            let mut y = (*x).parent;
            while !y.is_null() && x == (*y).right {
                x = y;
                y = (*y).parent;
            }
            y
        }
    }
    fn find_node(&self, key: K) -> *mut Node<K, V> {
        unsafe {
            let mut x = self.root;
            while !x.is_null() {
                let c = key.compare_to((*x).key);
                if c == 0 {
                    return x;
                }
                x = if c < 0 { (*x).left } else { (*x).right };
            }
            ptr::null_mut()
        }
    }
    fn get(&self, key: K) -> Option<&V> {
        let x = self.find_node(key);
        if x.is_null() {
            None
        } else {
            unsafe { Some(&(*x).value) }
        }
    }
    fn for_each(&self, mut f: impl FnMut(K, &V)) {
        if self.root.is_null() {
            return;
        }
        let mut x = Self::minimum(self.root);
        while !x.is_null() {
            unsafe {
                f((*x).key, &(*x).value);
            }
            x = Self::successor(x);
        }
    }
    fn left_rotate(&mut self, x: *mut Node<K, V>) {
        unsafe {
            let y = (*x).right;
            (*x).right = (*y).left;
            if !(*y).left.is_null() {
                (*(*y).left).parent = x;
            }
            (*y).parent = (*x).parent;
            if (*x).parent.is_null() {
                self.root = y;
            } else if x == (*(*x).parent).left {
                (*(*x).parent).left = y;
            } else {
                (*(*x).parent).right = y;
            }
            (*y).left = x;
            (*x).parent = y;
        }
    }
    fn right_rotate(&mut self, y: *mut Node<K, V>) {
        unsafe {
            let x = (*y).left;
            (*y).left = (*x).right;
            if !(*x).right.is_null() {
                (*(*x).right).parent = y;
            }
            (*x).parent = (*y).parent;
            if (*y).parent.is_null() {
                self.root = x;
            } else if y == (*(*y).parent).left {
                (*(*y).parent).left = x;
            } else {
                (*(*y).parent).right = x;
            }
            (*x).right = y;
            (*y).parent = x;
        }
    }
    fn put(&mut self, key: K, value: V) -> Option<V> {
        unsafe {
            let mut y = ptr::null_mut();
            let mut x = self.root;
            while !x.is_null() {
                y = x;
                let c = key.compare_to((*x).key);
                if c < 0 {
                    x = (*x).left;
                } else if c > 0 {
                    x = (*x).right;
                } else {
                    return Some(std::mem::replace(&mut (*x).value, value));
                }
            }
            let mut owner = Box::new(Node {
                key,
                value,
                left: ptr::null_mut(),
                right: ptr::null_mut(),
                parent: y,
                red: true,
            });
            let z = &mut *owner as *mut Node<K, V>;
            self.owners.append(owner);
            if y.is_null() {
                self.root = z;
            } else if key.compare_to((*y).key) < 0 {
                (*y).left = z;
            } else {
                (*y).right = z;
            }
            x = z;
            while x != self.root && (*(*x).parent).red {
                if (*x).parent == (*(*(*x).parent).parent).left {
                    y = (*(*(*x).parent).parent).right;
                    if !y.is_null() && (*y).red {
                        (*(*x).parent).red = false;
                        (*y).red = false;
                        (*(*(*x).parent).parent).red = true;
                        x = (*(*x).parent).parent;
                    } else {
                        if x == (*(*x).parent).right {
                            x = (*x).parent;
                            self.left_rotate(x);
                        }
                        (*(*x).parent).red = false;
                        (*(*(*x).parent).parent).red = true;
                        self.right_rotate((*(*x).parent).parent);
                    }
                } else {
                    y = (*(*(*x).parent).parent).left;
                    if !y.is_null() && (*y).red {
                        (*(*x).parent).red = false;
                        (*y).red = false;
                        (*(*(*x).parent).parent).red = true;
                        x = (*(*x).parent).parent;
                    } else {
                        if x == (*(*x).parent).left {
                            x = (*x).parent;
                            self.right_rotate(x);
                        }
                        (*(*x).parent).red = false;
                        (*(*(*x).parent).parent).red = true;
                        self.left_rotate((*(*x).parent).parent);
                    }
                }
            }
            (*self.root).red = false;
            None
        }
    }
    fn black(x: *mut Node<K, V>) -> bool {
        unsafe { x.is_null() || !(*x).red }
    }
    fn remove_fixup(&mut self, mut x: *mut Node<K, V>, mut p: *mut Node<K, V>) {
        unsafe {
            while x != self.root && Self::black(x) {
                if x == (*p).left {
                    let mut w = (*p).right;
                    if (*w).red {
                        (*w).red = false;
                        (*p).red = true;
                        self.left_rotate(p);
                        w = (*p).right;
                    }
                    if Self::black((*w).left) && Self::black((*w).right) {
                        (*w).red = true;
                        x = p;
                        p = (*x).parent;
                    } else {
                        if Self::black((*w).right) {
                            (*(*w).left).red = false;
                            (*w).red = true;
                            self.right_rotate(w);
                            w = (*p).right;
                        }
                        (*w).red = (*p).red;
                        (*p).red = false;
                        if !(*w).right.is_null() {
                            (*(*w).right).red = false;
                        }
                        self.left_rotate(p);
                        x = self.root;
                        p = (*x).parent;
                    }
                } else {
                    let mut w = (*p).left;
                    if (*w).red {
                        (*w).red = false;
                        (*p).red = true;
                        self.right_rotate(p);
                        w = (*p).left;
                    }
                    if Self::black((*w).right) && Self::black((*w).left) {
                        (*w).red = true;
                        x = p;
                        p = (*x).parent;
                    } else {
                        if Self::black((*w).left) {
                            (*(*w).right).red = false;
                            (*w).red = true;
                            self.left_rotate(w);
                            w = (*p).left;
                        }
                        (*w).red = (*p).red;
                        (*p).red = false;
                        if !(*w).left.is_null() {
                            (*(*w).left).red = false;
                        }
                        self.right_rotate(p);
                        x = self.root;
                        p = (*x).parent;
                    }
                }
            }
            if !x.is_null() {
                (*x).red = false;
            }
        }
    }
    fn remove(&mut self, key: K) -> Option<V>
    where
        V: Clone,
    {
        unsafe {
            let z = self.find_node(key);
            if z.is_null() {
                return None;
            }
            let y = if (*z).left.is_null() || (*z).right.is_null() {
                z
            } else {
                Self::successor(z)
            };
            let x = if !(*y).left.is_null() {
                (*y).left
            } else {
                (*y).right
            };
            let mut p = (*y).parent;
            if !x.is_null() {
                (*x).parent = (*y).parent;
                p = (*x).parent;
            }
            if (*y).parent.is_null() {
                self.root = x;
            } else if y == (*(*y).parent).left {
                (*(*y).parent).left = x;
            } else {
                (*(*y).parent).right = x;
            }
            if y != z {
                if !(*y).red {
                    self.remove_fixup(x, p);
                }
                (*y).parent = (*z).parent;
                (*y).red = (*z).red;
                (*y).left = (*z).left;
                (*y).right = (*z).right;
                if !(*z).left.is_null() {
                    (*(*z).left).parent = y;
                }
                if !(*z).right.is_null() {
                    (*(*z).right).parent = y;
                }
                if !(*z).parent.is_null() {
                    if (*(*z).parent).left == z {
                        (*(*z).parent).left = y;
                    } else {
                        (*(*z).parent).right = y;
                    }
                } else {
                    self.root = y;
                }
            } else if !(*y).red {
                self.remove_fixup(x, p);
            }
            Some((*z).value.clone())
        }
    }
}
#[derive(Clone, Copy)]
struct Vector2D {
    x: f64,
    y: f64,
}
impl Vector2D {
    fn plus(self, b: Self) -> Self {
        Self {
            x: self.x + b.x,
            y: self.y + b.y,
        }
    }
    fn minus(self, b: Self) -> Self {
        Self {
            x: self.x - b.x,
            y: self.y - b.y,
        }
    }
}
fn compare_numbers(a: f64, b: f64) -> i32 {
    if a == b {
        0
    } else if a < b {
        -1
    } else if a > b || !a.is_nan() {
        1
    } else {
        -1
    }
}
impl Compare for Vector2D {
    fn compare_to(self, b: Self) -> i32 {
        let c = compare_numbers(self.x, b.x);
        if c != 0 {
            c
        } else {
            compare_numbers(self.y, b.y)
        }
    }
}
#[derive(Clone, Copy)]
struct CallSign(usize);
impl Compare for CallSign {
    fn compare_to(self, b: Self) -> i32 {
        if self.0 == b.0 {
            0
        } else if self.0 < b.0 {
            -1
        } else {
            1
        }
    }
}
#[derive(Clone, Copy)]
struct Vector3D {
    x: f64,
    y: f64,
    z: f64,
}
impl Vector3D {
    fn plus(self, b: Self) -> Self {
        Self {
            x: self.x + b.x,
            y: self.y + b.y,
            z: self.z + b.z,
        }
    }
    fn minus(self, b: Self) -> Self {
        Self {
            x: self.x - b.x,
            y: self.y - b.y,
            z: self.z - b.z,
        }
    }
    fn dot(self, b: Self) -> f64 {
        self.x * b.x + self.y * b.y + self.z * b.z
    }
    fn squared_magnitude(self) -> f64 {
        self.dot(self)
    }
    fn magnitude(self) -> f64 {
        self.squared_magnitude().sqrt()
    }
    fn times(self, n: f64) -> Self {
        Self {
            x: self.x * n,
            y: self.y * n,
            z: self.z * n,
        }
    }
}
struct Motion {
    callsign: CallSign,
    pos_one: Vector3D,
    pos_two: Vector3D,
}
#[allow(dead_code)]
struct Collision {
    aircraft_a: CallSign,
    aircraft_b: CallSign,
    position: Vector3D,
}
struct Aircraft {
    callsign: CallSign,
    position: Vector3D,
}
const MIN_X: f64 = 0.;
const MIN_Y: f64 = 0.;
const MIN_Z: f64 = 0.;
const MAX_X: f64 = 1000.;
const MAX_Y: f64 = 1000.;
const MAX_Z: f64 = 10.;
const PROXIMITY_RADIUS: f64 = 1.;
const GOOD_VOXEL_SIZE: f64 = 2.;
const HORIZONTAL: Vector2D = Vector2D {
    x: GOOD_VOXEL_SIZE,
    y: 0.,
};
const VERTICAL: Vector2D = Vector2D {
    x: 0.,
    y: GOOD_VOXEL_SIZE,
};
type MotionRef = Rc<Motion>;
type MotionVector = Rc<RefCell<SOMVector<MotionRef>>>;
type VoxelMap = RedBlackTree<Vector2D, MotionVector>;
fn is_in_voxel(voxel: Vector2D, m: &Motion) -> bool {
    if voxel.x > MAX_X || voxel.x < MIN_X || voxel.y > MAX_Y || voxel.y < MIN_Y {
        return false;
    }
    let init = m.pos_one;
    let fin = m.pos_two;
    let vs = GOOD_VOXEL_SIZE;
    let r = PROXIMITY_RADIUS / 2.;
    let (vx, x0, xv) = (voxel.x, init.x, fin.x - init.x);
    let (vy, y0, yv) = (voxel.y, init.y, fin.y - init.y);
    let (mut low_x, mut high_x) = ((vx - r - x0) / xv, (vx + vs + r - x0) / xv);
    if xv < 0. {
        std::mem::swap(&mut low_x, &mut high_x);
    }
    let (mut low_y, mut high_y) = ((vy - r - y0) / yv, (vy + vs + r - y0) / yv);
    if yv < 0. {
        std::mem::swap(&mut low_y, &mut high_y);
    }
    ((xv == 0. && vx <= x0 + r && x0 - r <= vx + vs)
        || ((low_x <= 1. && 1. <= high_x)
            || (low_x <= 0. && 0. <= high_x)
            || (0. <= low_x && high_x <= 1.)))
        && ((yv == 0. && vy <= y0 + r && y0 - r <= vy + vs)
            || ((low_y <= 1. && 1. <= high_y)
                || (low_y <= 0. && 0. <= high_y)
                || (0. <= low_y && high_y <= 1.)))
        && (xv == 0.
            || yv == 0.
            || (low_y <= high_x && high_x <= high_y)
            || (low_y <= low_x && low_x <= high_y)
            || (low_x <= low_y && high_y <= high_x))
}
fn put_into_map(map: &mut VoxelMap, voxel: Vector2D, m: &MotionRef) {
    let vec = if let Some(v) = map.get(voxel) {
        Rc::clone(v)
    } else {
        let v = Rc::new(RefCell::new(SOMVector::new()));
        map.put(voxel, Rc::clone(&v));
        v
    };
    vec.borrow_mut().append(Rc::clone(m));
}
// Across the fixed 200 frames, dx < 0.11 and |dy| < 0.21, independently
// of aircraft count. Candidate voxel-origin intervals have length at most
// 2 + 1 + 0.21 < 3.3 < 4 on a grid of spacing 2: at most two origins per
// axis, four passing voxels. Each is marked once. Recursive depth is at most
// five (including a rejecting/seen child), with at most 1 + 8*4 = 33 calls.
fn recurse(
    map: &mut VoxelMap,
    seen: &mut RedBlackTree<Vector2D, bool>,
    next: Vector2D,
    m: &MotionRef,
) {
    if !is_in_voxel(next, m) {
        return;
    }
    if seen.put(next, true).is_some() {
        return;
    }
    put_into_map(map, next, m);
    recurse(map, seen, next.minus(HORIZONTAL), m);
    recurse(map, seen, next.plus(HORIZONTAL), m);
    recurse(map, seen, next.minus(VERTICAL), m);
    recurse(map, seen, next.plus(VERTICAL), m);
    recurse(map, seen, next.minus(HORIZONTAL).minus(VERTICAL), m);
    recurse(map, seen, next.minus(HORIZONTAL).plus(VERTICAL), m);
    recurse(map, seen, next.plus(HORIZONTAL).minus(VERTICAL), m);
    recurse(map, seen, next.plus(HORIZONTAL).plus(VERTICAL), m);
}
fn voxel_hash(p: Vector3D) -> Vector2D {
    let mut v = Vector2D {
        x: GOOD_VOXEL_SIZE * f64::from((p.x / GOOD_VOXEL_SIZE) as i32),
        y: GOOD_VOXEL_SIZE * f64::from((p.y / GOOD_VOXEL_SIZE) as i32),
    };
    if p.x < 0. {
        v.x -= GOOD_VOXEL_SIZE;
    }
    if p.y < 0. {
        v.y -= GOOD_VOXEL_SIZE;
    }
    v
}
fn draw_motion_on_voxel_map(map: &mut VoxelMap, m: &MotionRef) {
    let mut seen = RedBlackTree::new();
    recurse(map, &mut seen, voxel_hash(m.pos_one), m);
}
fn reduce_collision_set(motions: &SOMVector<MotionRef>) -> SOMVector<MotionVector> {
    let mut map = RedBlackTree::new();
    motions.for_each(|m| draw_motion_on_voxel_map(&mut map, m));
    let mut result = SOMVector::new();
    map.for_each(|_, v| {
        if v.borrow().size() > 1 {
            result.append(Rc::clone(v));
        }
    });
    result
}
impl Motion {
    fn delta(&self) -> Vector3D {
        self.pos_two.minus(self.pos_one)
    }
    fn find_intersection(&self, other: &Self) -> Option<Vector3D> {
        let (init1, init2) = (self.pos_one, other.pos_one);
        let (vec1, vec2) = (self.delta(), other.delta());
        let radius = PROXIMITY_RADIUS;
        let a = vec2.minus(vec1).squared_magnitude();
        if a != 0. {
            let b = 2. * init1.minus(init2).dot(vec1.minus(vec2));
            let c = -radius * radius + init2.minus(init1).squared_magnitude();
            let discr = b * b - 4. * a * c;
            if discr < 0. {
                return None;
            }
            let (v1, v2) = (
                (-b - discr.sqrt()) / (2. * a),
                (-b + discr.sqrt()) / (2. * a),
            );
            if v1 <= v2
                && ((v1 <= 1. && 1. <= v2) || (v1 <= 0. && 0. <= v2) || (0. <= v1 && v2 <= 1.))
            {
                let v = if v1 <= 0. { 0. } else { v1 };
                let result1 = init1.plus(vec1.times(v));
                let result2 = init2.plus(vec2.times(v));
                let result = result1.plus(result2).times(0.5);
                if result.x >= MIN_X
                    && result.x <= MAX_X
                    && result.y >= MIN_Y
                    && result.y <= MAX_Y
                    && result.z >= MIN_Z
                    && result.z <= MAX_Z
                {
                    return Some(result);
                }
            }
            return None;
        }
        if init2.minus(init1).magnitude() <= radius {
            Some(init1.plus(init2).times(0.5))
        } else {
            None
        }
    }
}
struct CollisionDetector {
    state: RedBlackTree<CallSign, Vector3D>,
}
impl CollisionDetector {
    fn new() -> Self {
        Self {
            state: RedBlackTree::new(),
        }
    }
    fn handle_new_frame(&mut self, frame: &SOMVector<Aircraft>) -> SOMVector<Collision> {
        let mut motions = SOMVector::new();
        let mut seen = RedBlackTree::new();
        frame.for_each(|a| {
            let old = self.state.put(a.callsign, a.position).unwrap_or(a.position);
            seen.put(a.callsign, true);
            motions.append(Rc::new(Motion {
                callsign: a.callsign,
                pos_one: old,
                pos_two: a.position,
            }));
        });
        let mut to_remove = SOMVector::new();
        self.state.for_each(|k, _| {
            if seen.get(k).is_none() {
                to_remove.append(k);
            }
        });
        to_remove.for_each(|k| {
            self.state.remove(*k);
        });
        let all_reduced = reduce_collision_set(&motions);
        let mut collisions = SOMVector::new();
        all_reduced.for_each(|group| {
            let reduced = group.borrow();
            for i in 0..reduced.size() {
                let m1 = reduced.at(i);
                for j in i + 1..reduced.size() {
                    let m2 = reduced.at(j);
                    if let Some(p) = m1.find_intersection(m2) {
                        collisions.append(Collision {
                            aircraft_a: m1.callsign,
                            aircraft_b: m2.callsign,
                            position: p,
                        });
                    }
                }
            }
        });
        collisions
    }
}
struct Simulator {
    aircraft: SOMVector<CallSign>,
}
impl Simulator {
    fn new(n: usize) -> Self {
        let mut s = Self {
            aircraft: SOMVector::new(),
        };
        for i in 0..n {
            s.aircraft.append(CallSign(i));
        }
        s
    }
    fn simulate(&self, time: f64) -> SOMVector<Aircraft> {
        let mut frame = SOMVector::new();
        for i in (0..self.aircraft.size()).step_by(2) {
            frame.append(Aircraft {
                callsign: *self.aircraft.at(i),
                position: Vector3D {
                    x: time,
                    y: time.cos() * 2. + i as f64 * 3.,
                    z: 10.,
                },
            });
            frame.append(Aircraft {
                callsign: *self.aircraft.at(i + 1),
                position: Vector3D {
                    x: time,
                    y: time.sin() * 2. + i as f64 * 3.,
                    z: 10.,
                },
            });
        }
        frame
    }
}
fn cd(n: usize) -> usize {
    let simulator = Simulator::new(n);
    let mut detector = CollisionDetector::new();
    let mut total = 0;
    for i in 0..200 {
        total += detector
            .handle_new_frame(&simulator.simulate(i as f64 / 10.))
            .size();
    }
    total
}
fn expected(n: usize) -> usize {
    match n {
        2 => 42,
        10 => 390,
        100 => 4305,
        200 => 8655,
        250 => 10830,
        500 | 1000 => 14484,
        _ => panic!("no AWFY verification result for aircraft count"),
    }
}
fn main() {
    let n = std::env::args()
        .nth(1)
        .map(|s| s.parse::<usize>().expect("aircraft count"))
        .unwrap_or(1000);
    let want = expected(n);
    let actual = cd(n);
    assert_eq!(actual, want, "AWFY CD verification");
    println!("{actual}");
}
