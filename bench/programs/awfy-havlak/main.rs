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
// Copyright 2011 Google Inc., Apache-2.0; SOM Copyright Stefan Marr, MIT.
// Full notices are in LICENSE and the original sources.
use std::env;

struct Vector<T> {
    storage: Vec<Option<T>>,
    first: usize,
    last: usize,
}
impl<T> Vector<T> {
    fn new(capacity: usize) -> Self {
        Self {
            storage: (0..capacity).map(|_| None).collect(),
            first: 0,
            last: 0,
        }
    }
    fn at(&self, i: usize) -> Option<&T> {
        self.storage.get(i).and_then(Option::as_ref)
    }
    fn at_mut(&mut self, i: usize) -> Option<&mut T> {
        self.storage.get_mut(i).and_then(Option::as_mut)
    }
    fn grow(&mut self, n: usize) {
        let mut storage: Vec<Option<T>> = (0..n).map(|_| None).collect();
        for (i, value) in self.storage.iter_mut().enumerate() {
            storage[i] = value.take();
        }
        self.storage = storage;
    }
    fn at_put(&mut self, i: usize, value: T) {
        if self.storage.is_empty() {
            self.grow((i + 1).max(10));
        } else if i >= self.storage.len() {
            let mut n = self.storage.len();
            while n <= i {
                n *= 2;
            }
            self.grow(n);
        }
        self.storage[i] = Some(value);
        self.last = self.last.max(i + 1);
    }
    fn append(&mut self, value: T) {
        if self.storage.is_empty() {
            self.grow(10);
        } else if self.last >= self.storage.len() {
            self.grow(self.storage.len() * 2);
        }
        self.storage[self.last] = Some(value);
        self.last += 1;
    }
    fn size(&self) -> usize {
        self.last - self.first
    }
    fn remove_first(&mut self) -> Option<&T> {
        if self.first == self.last {
            return None;
        }
        self.first += 1;
        self.at(self.first - 1)
    }
    fn remove_all(&mut self) {
        self.first = 0;
        self.last = 0;
        self.storage = (0..self.storage.len()).map(|_| None).collect();
    }
}
impl<T: PartialEq> Vector<T> {
    fn has(&self, value: &T) -> bool {
        (self.first..self.last).any(|i| self.at(i) == Some(value))
    }
}
struct Set {
    items: Vector<usize>,
}
impl Set {
    fn new() -> Self {
        Self {
            items: Vector::new(10),
        }
    }
    fn add(&mut self, value: usize) {
        if !self.items.has(&value) {
            self.items.append(value);
        }
    }
}
struct BasicBlock {
    name: usize,
    in_edges: Vector<usize>,
    out_edges: Vector<usize>,
}
struct Edge {
    _from: usize,
    _to: usize,
}
struct Cfg {
    start: Option<usize>,
    blocks: Vector<Box<BasicBlock>>,
    edges: Vector<Box<Edge>>,
}
impl Cfg {
    fn new() -> Self {
        Self {
            start: None,
            blocks: Vector::new(0),
            edges: Vector::new(0),
        }
    }
    fn create_node(&mut self, name: usize) -> usize {
        if self.blocks.at(name).is_none() {
            self.blocks.at_put(
                name,
                Box::new(BasicBlock {
                    name,
                    in_edges: Vector::new(2),
                    out_edges: Vector::new(2),
                }),
            );
        }
        if self.blocks.size() == 1 {
            self.start = Some(name);
        }
        name
    }
    fn edge(&mut self, from: usize, to: usize) {
        let f = self.create_node(from);
        let t = self.create_node(to);
        self.blocks.at_mut(f).unwrap().out_edges.append(t);
        self.blocks.at_mut(t).unwrap().in_edges.append(f);
        self.edges.append(Box::new(Edge { _from: f, _to: t }));
    }
}
struct Entry {
    hash: u32,
    key: usize,
    value: usize,
    next: Option<usize>,
}
struct IdentityDictionary {
    buckets: Vec<Option<usize>>,
    entries: Vec<Box<Entry>>,
    size: usize,
}
impl IdentityDictionary {
    fn new() -> Self {
        Self {
            buckets: vec![None; 16],
            entries: Vec::new(),
            size: 0,
        }
    }
    fn hash(key: usize) -> u32 {
        let hash = key as u32;
        hash ^ (hash >> 16)
    }
    fn at(&self, key: usize) -> Option<usize> {
        let h = Self::hash(key);
        let mut current = self.buckets[h as usize & (self.buckets.len() - 1)];
        while let Some(i) = current {
            let e = &self.entries[i];
            if e.hash == h && e.key == key {
                return Some(e.value);
            }
            current = e.next;
        }
        None
    }
    fn entry(&mut self, key: usize, value: usize, hash: u32) -> usize {
        let id = self.entries.len();
        self.entries.push(Box::new(Entry {
            key,
            value,
            hash,
            next: None,
        }));
        id
    }
    fn at_put(&mut self, key: usize, value: usize) {
        let h = Self::hash(key);
        let bucket = h as usize & (self.buckets.len() - 1);
        if let Some(mut current) = self.buckets[bucket] {
            loop {
                if self.entries[current].hash == h && self.entries[current].key == key {
                    self.entries[current].value = value;
                    break;
                }
                if let Some(next) = self.entries[current].next {
                    current = next;
                } else {
                    let new = self.entry(key, value, h);
                    self.entries[current].next = Some(new);
                    self.size += 1;
                    break;
                }
            }
        } else {
            let new = self.entry(key, value, h);
            self.buckets[bucket] = Some(new);
            self.size += 1;
        }
        if self.size > self.buckets.len() {
            self.resize();
        }
    }
    fn resize(&mut self) {
        let n = self.buckets.len();
        let old = std::mem::replace(&mut self.buckets, vec![None; n * 2]);
        for (i, head) in old.into_iter().enumerate() {
            let Some(head) = head else {
                continue;
            };
            if self.entries[head].next.is_none() {
                self.buckets[self.entries[head].hash as usize & (n * 2 - 1)] = Some(head);
                continue;
            }
            let (mut lo_head, mut lo_tail, mut hi_head, mut hi_tail): (
                Option<usize>,
                Option<usize>,
                Option<usize>,
                Option<usize>,
            ) = (None, None, None, None);
            let mut current = Some(head);
            while let Some(id) = current {
                if self.entries[id].hash as usize & n == 0 {
                    if let Some(tail) = lo_tail {
                        self.entries[tail].next = Some(id);
                    } else {
                        lo_head = Some(id);
                    }
                    lo_tail = Some(id);
                } else {
                    if let Some(tail) = hi_tail {
                        self.entries[tail].next = Some(id);
                    } else {
                        hi_head = Some(id);
                    }
                    hi_tail = Some(id);
                }
                current = self.entries[id].next;
            }
            if let Some(tail) = lo_tail {
                self.entries[tail].next = None;
                self.buckets[i] = lo_head;
            }
            if let Some(tail) = hi_tail {
                self.entries[tail].next = None;
                self.buckets[i + n] = hi_head;
            }
        }
    }
    fn remove_all(&mut self) {
        self.buckets = vec![None; self.buckets.len()];
        self.entries.clear();
        self.size = 0;
    }
}
struct SimpleLoop {
    _reducible: bool,
    parent: Option<usize>,
    root: bool,
    nesting: usize,
    depth: usize,
    counter: usize,
    blocks: Set,
    children: Set,
    _header: Option<usize>,
}
impl SimpleLoop {
    fn new(bb: Option<usize>, reducible: bool) -> Self {
        let mut blocks = Set::new();
        if let Some(bb) = bb {
            blocks.add(bb);
        }
        Self {
            _reducible: reducible,
            parent: None,
            root: false,
            nesting: 0,
            depth: 0,
            counter: 0,
            blocks,
            children: Set::new(),
            _header: bb,
        }
    }
    fn set_nesting(&mut self, n: usize) {
        self.nesting = n;
        if n == 0 {
            self.root = true;
        }
    }
}
struct Lsg {
    counter: usize,
    loops: Vector<Box<SimpleLoop>>,
    root: usize,
}
impl Lsg {
    fn new() -> Self {
        let mut root = Box::new(SimpleLoop::new(None, true));
        root.set_nesting(0);
        root.counter = 0;
        let mut loops = Vector::new(0);
        loops.append(root);
        Self {
            counter: 1,
            loops,
            root: 0,
        }
    }
    fn create(&mut self, bb: usize, reducible: bool) -> usize {
        let mut value = Box::new(SimpleLoop::new(Some(bb), reducible));
        value.counter = self.counter;
        self.counter += 1;
        let id = self.loops.last;
        self.loops.append(value);
        id
    }
    fn set_parent(&mut self, id: usize, parent: usize) {
        self.loops.at_mut(id).unwrap().parent = Some(parent);
        self.loops.at_mut(parent).unwrap().children.add(id);
    }
    fn calculate_nesting(&mut self) {
        for id in self.loops.first..self.loops.last {
            let value = self.loops.at(id).unwrap();
            if !value.root && value.parent.is_none() {
                self.set_parent(id, self.root);
            }
        }
        self.calculate_nesting_rec(self.root, 0);
    }
    // The published fixed graph has 5213 nodes; this reads no external graph.
    fn calculate_nesting_rec(&mut self, id: usize, depth: usize) {
        self.loops.at_mut(id).unwrap().depth = depth;
        let mut i = self.loops.at(id).unwrap().children.items.first;
        while i < self.loops.at(id).unwrap().children.items.last {
            let child = *self.loops.at(id).unwrap().children.items.at(i).unwrap();
            self.calculate_nesting_rec(child, depth + 1);
            let nesting = 1 + self.loops.at(child).unwrap().nesting;
            if self.loops.at(id).unwrap().nesting < nesting {
                self.loops.at_mut(id).unwrap().set_nesting(nesting);
            }
            i += 1;
        }
    }
}
struct UnionFindNode {
    parent: usize,
    bb: Option<usize>,
    dfs: usize,
    loop_id: Option<usize>,
}
impl UnionFindNode {
    fn new() -> Self {
        Self {
            parent: 0,
            bb: None,
            dfs: 0,
            loop_id: None,
        }
    }
}
const UNVISITED: usize = 2147483647;
const MAX_NON_BACK_PREDS: usize = 32 * 1024; // The published safeguard, not a new port limit.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    NonHeader,
    Dead,
    Reducible,
    Irreducible,
    SelfLoop,
}
struct Finder<'a> {
    non_back: Vector<Box<Set>>,
    back: Vector<Box<Vector<usize>>>,
    number: IdentityDictionary,
    max_size: usize,
    header: Vec<usize>,
    kind: Vec<Kind>,
    last: Vec<usize>,
    nodes: Vec<Box<UnionFindNode>>,
    cfg: &'a Cfg,
    lsg: &'a mut Lsg,
}
impl<'a> Finder<'a> {
    fn new(cfg: &'a Cfg, lsg: &'a mut Lsg) -> Self {
        Self {
            non_back: Vector::new(0),
            back: Vector::new(0),
            number: IdentityDictionary::new(),
            max_size: 0,
            header: Vec::new(),
            kind: Vec::new(),
            last: Vec::new(),
            nodes: Vec::new(),
            cfg,
            lsg,
        }
    }
    fn ancestor(&self, w: usize, v: usize) -> bool {
        w <= v && v <= self.last[w]
    }
    fn dfs(&mut self, bb: usize, current: usize) -> usize {
        self.nodes[current].parent = current;
        self.nodes[current].bb = Some(bb);
        self.nodes[current].dfs = current;
        self.nodes[current].loop_id = None;
        self.number
            .at_put(self.cfg.blocks.at(bb).unwrap().name, current);
        let mut last = current;
        let edges = &self.cfg.blocks.at(bb).unwrap().out_edges;
        for i in 0..edges.size() {
            let target = *edges.at(i).unwrap();
            if self.number.at(target) == Some(UNVISITED) {
                last = self.dfs(target, last + 1);
            }
        }
        self.last[current] = last;
        last
    }
    fn init_all(&mut self) {
        for i in self.cfg.blocks.first..self.cfg.blocks.last {
            let bb = self.cfg.blocks.at(i).unwrap();
            self.number.at_put(bb.name, UNVISITED);
        }
        self.dfs(self.cfg.start.unwrap(), 0);
    }
    fn identify_edges(&mut self, size: usize) {
        for w in 0..size {
            self.header[w] = 0;
            self.kind[w] = Kind::NonHeader;
            if let Some(bb) = self.nodes[w].bb {
                self.process_edges(bb, w);
            } else {
                self.kind[w] = Kind::Dead;
            }
        }
    }
    fn process_edges(&mut self, bb: usize, w: usize) {
        let edges = &self.cfg.blocks.at(bb).unwrap().in_edges;
        if edges.size() > 0 {
            for i in edges.first..edges.last {
                let v = self.number.at(*edges.at(i).unwrap()).unwrap();
                if v != UNVISITED {
                    if self.ancestor(w, v) {
                        self.back.at_mut(w).unwrap().append(v);
                    } else {
                        self.non_back.at_mut(w).unwrap().add(v);
                    }
                }
            }
        }
    }
    fn find_set(&mut self, start: usize) -> usize {
        let mut list = Vector::new(0);
        let mut node = start;
        while node != self.nodes[node].parent {
            let parent = self.nodes[node].parent;
            if parent != self.nodes[parent].parent {
                list.append(node);
            }
            node = parent;
        }
        // Preserve JS's starting receiver parent, including rereading it each time.
        for i in list.first..list.last {
            let id = *list.at(i).unwrap();
            self.nodes[id].parent = self.nodes[start].parent;
        }
        node
    }
    fn find_loops(&mut self) {
        if self.cfg.start.is_none() {
            return;
        }
        let size = self.cfg.blocks.size();
        self.non_back.remove_all();
        self.back.remove_all();
        self.number.remove_all();
        if size > self.max_size {
            self.header = vec![0; size];
            self.kind = vec![Kind::NonHeader; size];
            self.last = vec![0; size];
            self.nodes = Vec::with_capacity(size);
            self.max_size = size;
        }
        for i in 0..size {
            self.non_back.append(Box::new(Set::new()));
            self.back.append(Box::new(Vector::new(0)));
            if i < self.nodes.len() {
                self.nodes[i] = Box::new(UnionFindNode::new());
            } else {
                self.nodes.push(Box::new(UnionFindNode::new()));
            }
        }
        self.init_all();
        self.identify_edges(size);
        self.header[0] = 0;
        for w in (0..size).rev() {
            let mut pool = Vector::new(0);
            let Some(bb) = self.nodes[w].bb else {
                continue;
            };
            self.step_d(w, &mut pool);
            let mut work = Vector::new(0);
            for i in pool.first..pool.last {
                work.append(*pool.at(i).unwrap());
            }
            if pool.size() != 0 {
                self.kind[w] = Kind::Reducible;
            }
            while work.size() != 0 {
                let x = *work.remove_first().unwrap();
                if self.non_back.at(self.nodes[x].dfs).unwrap().items.size() > MAX_NON_BACK_PREDS {
                    return;
                }
                self.step_e(w, &mut pool, &mut work, x);
            }
            if pool.size() > 0 || self.kind[w] == Kind::SelfLoop {
                let id = self.lsg.create(bb, self.kind[w] != Kind::Irreducible);
                self.set_loop_attributes(w, &pool, id);
            }
        }
    }
    fn step_e(&mut self, w: usize, pool: &mut Vector<usize>, work: &mut Vector<usize>, x: usize) {
        let index = self.nodes[x].dfs;
        let mut i = self.non_back.at(index).unwrap().items.first;
        while i < self.non_back.at(index).unwrap().items.last {
            let iter = *self.non_back.at(index).unwrap().items.at(i).unwrap();
            let ydash = self.find_set(iter);
            let dfs = self.nodes[ydash].dfs;
            if !self.ancestor(w, dfs) {
                self.kind[w] = Kind::Irreducible;
                self.non_back.at_mut(w).unwrap().add(dfs);
            } else if dfs != w && !pool.has(&ydash) {
                work.append(ydash);
                pool.append(ydash);
            }
            i += 1;
        }
    }
    fn set_loop_attributes(&mut self, w: usize, pool: &Vector<usize>, id: usize) {
        self.nodes[w].loop_id = Some(id);
        for i in pool.first..pool.last {
            let node = *pool.at(i).unwrap();
            self.header[self.nodes[node].dfs] = w;
            self.nodes[node].parent = w;
            if let Some(child) = self.nodes[node].loop_id {
                self.lsg.set_parent(child, id);
            } else {
                self.lsg
                    .loops
                    .at_mut(id)
                    .unwrap()
                    .blocks
                    .add(self.nodes[node].bb.unwrap());
            }
        }
    }
    fn step_d(&mut self, w: usize, pool: &mut Vector<usize>) {
        let mut i = self.back.at(w).unwrap().first;
        while i < self.back.at(w).unwrap().last {
            let v = *self.back.at(w).unwrap().at(i).unwrap();
            if v != w {
                let found = self.find_set(v);
                pool.append(found);
            } else {
                self.kind[w] = Kind::SelfLoop;
            }
            i += 1;
        }
    }
}
struct App {
    cfg: Cfg,
    lsg: Lsg,
}
impl App {
    fn new() -> Self {
        let mut cfg = Cfg::new();
        cfg.create_node(0);
        Self {
            cfg,
            lsg: Lsg::new(),
        }
    }
    fn diamond(&mut self, start: usize) -> usize {
        self.cfg.edge(start, start + 1);
        self.cfg.edge(start, start + 2);
        self.cfg.edge(start + 1, start + 3);
        self.cfg.edge(start + 2, start + 3);
        start + 3
    }
    fn straight(&mut self, start: usize, n: usize) -> usize {
        for i in 0..n {
            self.cfg.edge(start + i, start + i + 1);
        }
        start + n
    }
    fn base_loop(&mut self, from: usize) -> usize {
        let header = self.straight(from, 1);
        let diamond1 = self.diamond(header);
        let d11 = self.straight(diamond1, 1);
        let diamond2 = self.diamond(d11);
        let mut footer = self.straight(diamond2, 1);
        self.cfg.edge(diamond2, d11);
        self.cfg.edge(diamond1, header);
        self.cfg.edge(footer, from);
        footer = self.straight(footer, 1);
        footer
    }
    fn construct_simple(&mut self) {
        self.cfg.create_node(0);
        self.base_loop(0);
        self.cfg.create_node(1);
        self.cfg.edge(0, 2);
    }
    fn construct(&mut self, par: usize, ppar: usize, pppar: usize) {
        let mut n = 2;
        for _ in 0..par {
            self.cfg.create_node(n + 1);
            self.cfg.edge(2, n + 1);
            n += 1;
            for _ in 0..ppar {
                let top = n;
                n = self.straight(n, 1);
                for _ in 0..pppar {
                    n = self.base_loop(n);
                }
                let bottom = self.straight(n, 1);
                self.cfg.edge(n, top);
                n = bottom;
            }
            self.cfg.edge(n, 1);
        }
    }
    fn main(
        &mut self,
        dummy: usize,
        iterations: usize,
        par: usize,
        ppar: usize,
        pppar: usize,
    ) -> (usize, usize) {
        self.construct_simple();
        for _ in 0..dummy {
            Finder::new(&self.cfg, &mut self.lsg).find_loops();
        }
        self.construct(par, ppar, pppar);
        Finder::new(&self.cfg, &mut self.lsg).find_loops();
        for _ in 0..iterations {
            Finder::new(&self.cfg, &mut Lsg::new()).find_loops();
        }
        self.lsg.calculate_nesting();
        (self.lsg.loops.size(), self.cfg.blocks.size())
    }
}
fn main() {
    let inner = env::args()
        .nth(1)
        .map(|s| s.parse::<usize>().unwrap())
        .unwrap_or(1);
    let (loops, nodes) = App::new().main(inner, 50, 10, 10, 5);
    println!("{loops}\n{nodes}");
}
