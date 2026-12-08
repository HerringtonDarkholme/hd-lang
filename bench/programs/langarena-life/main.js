// Copyright (c) 2026 'Konstantin Makarchev'
// 
// MIT License
// 
// Permission is hereby granted, free of charge, to any person obtaining
// a copy of this software and associated documentation files (the
// "Software"), to deal in the Software without restriction, including
// without limitation the rights to use, copy, modify, merge, publish,
// distribute, sublicense, and/or sell copies of the Software, and to
// permit persons to whom the Software is furnished to do so, subject to
// the following conditions:
// 
// The above copyright notice and this permission notice shall be
// included in all copies or substantial portions of the Software.
// 
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
// EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
// MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
// NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE
// LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
// OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION
// WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

// LangArena Game of Life, pin d16f6f6902c7e3064a16eedd2acac7f4ca04a2fd.
// Published algorithm and native representations preserved; see SOURCE.md.
const WIDTH = 64, HEIGHT = 64, GENERATIONS = 3000;
class Benchmark {}
class Helper {
  static IM = 139968;
  static IA = 3877;
  static IC = 29573;
  static INIT = 42;
  static lastValue = Helper.INIT;
  static get last() { return this.lastValue; }
  static set last(value) { this.lastValue = value; }
  static nextFloat(max = 1.0) {
    this.last = (this.last * this.IA + this.IC) % this.IM;
    return (max * this.last) / this.IM;
  }
  static configI64(_name, key) {
    if (key === "w") return WIDTH;
    if (key === "h") return HEIGHT;
    throw new Error(`unknown configuration ${key}`);
  }
}
class CellObj {
  constructor() {
    this.alive = false;
    this.nextState = false;
    this.neighbors = new Array(8);
    this.neighborCount = 0;
  }

  addNeighbor(cell) {
    this.neighbors[this.neighborCount++] = cell;
  }

  computeNextState() {
    let aliveNeighbors = 0;
    for (let i = 0; i < this.neighborCount; i++) {
      if (this.neighbors[i].alive) aliveNeighbors++;
    }

    if (this.alive) {
      this.nextState = aliveNeighbors === 2 || aliveNeighbors === 3;
    } else {
      this.nextState = aliveNeighbors === 3;
    }
  }

  update() {
    this.alive = this.nextState;
  }
}

class GameOfLifeGrid {
  constructor(width, height) {
    this.width = width;
    this.height = height;

    this.cells = new Array(height);
    for (let y = 0; y < height; y++) {
      this.cells[y] = new Array(width);
      for (let x = 0; x < width; x++) {
        this.cells[y][x] = new CellObj();
      }
    }

    this.linkNeighbors();
  }

  linkNeighbors() {
    for (let y = 0; y < this.height; y++) {
      for (let x = 0; x < this.width; x++) {
        const cell = this.cells[y][x];

        for (let dy = -1; dy <= 1; dy++) {
          for (let dx = -1; dx <= 1; dx++) {
            if (dx === 0 && dy === 0) continue;

            const ny = (y + dy + this.height) % this.height;
            const nx = (x + dx + this.width) % this.width;

            cell.addNeighbor(this.cells[ny][nx]);
          }
        }
      }
    }
  }

  nextGeneration() {
    for (let y = 0; y < this.height; y++) {
      for (let x = 0; x < this.width; x++) {
        this.cells[y][x].computeNextState();
      }
    }

    for (let y = 0; y < this.height; y++) {
      for (let x = 0; x < this.width; x++) {
        this.cells[y][x].update();
      }
    }
  }

  countAlive() {
    let count = 0;
    for (let y = 0; y < this.height; y++) {
      for (let x = 0; x < this.width; x++) {
        if (this.cells[y][x].alive) count++;
      }
    }
    return count;
  }

  computeHash() {
    const FNV_OFFSET_BASIS = 2166136261 >>> 0;
    const FNV_PRIME = 16777619 >>> 0;

    let hasher = FNV_OFFSET_BASIS;

    for (let y = 0; y < this.height; y++) {
      for (let x = 0; x < this.width; x++) {
        const alive = this.cells[y][x].alive ? 1 : 0;
        hasher = (hasher ^ alive) >>> 0;
        hasher = Math.imul(hasher, FNV_PRIME) >>> 0;
      }
    }

    return hasher >>> 0;
  }

  getCells() {
    return this.cells;
  }
}

class GameOfLife extends Benchmark {
  constructor() {
    super();
    this.width = Number(Helper.configI64(this.name, "w"));
    this.height = Number(Helper.configI64(this.name, "h"));
    this.grid = new GameOfLifeGrid(this.width, this.height);
  }

  prepare() {
    for (let y = 0; y < this.height; y++) {
      for (let x = 0; x < this.width; x++) {
        if (Helper.nextFloat() < 0.1) {
          this.grid.getCells()[y][x].alive = true;
        }
      }
    }
  }

  run(_iteration_id) {
    this.grid.nextGeneration();
  }

  checksum() {
    const alive = this.grid.countAlive();
    return (this.grid.computeHash() + alive) >>> 0;
  }

  get name() {
    return "Etc::GameOfLife";
  }
}

const game = new GameOfLife();
game.prepare();
for (let i = 0; i < GENERATIONS; ++i) game.run(i);
console.log(game.checksum());
