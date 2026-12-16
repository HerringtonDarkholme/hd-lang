// langarena Etc::GameOfLife: a 64x64 torus of cells, each holding its
// eight wrapped neighbour coordinates, stepped 3000 generations from a
// seed-42 random fill. Checksum is FNV-1a over cells plus the live count.

///|
let width : Int = 64

///|
let height : Int = 64

///|
let generations : Int = 3000

///|
let im : Int = 139968

///|
let ia : Int = 3877

///|
let ic : Int = 29573

///|
let last : Ref[Int] = { val: 42 }

///|
fn next_float(max : Double) -> Double {
  let new_last = (last.val * ia + ic) % im
  last.val = new_last
  max * new_last.to_double() / im.to_double()
}

///|
struct Cell {
  mut alive : Bool
  mut next_state : Bool
  neighbors : Array[(Int, Int)]
}

///|
fn Cell::compute_next_state(self : Cell, cells : Array[Array[Cell]]) -> Bool {
  let mut alive_neighbors = 0
  for pair in self.neighbors {
    let (x, y) = pair
    if cells[y][x].alive {
      alive_neighbors = alive_neighbors + 1
    }
  }
  if self.alive {
    alive_neighbors == 2 || alive_neighbors == 3
  } else {
    alive_neighbors == 3
  }
}

///|
struct Grid {
  width : Int
  height : Int
  cells : Array[Array[Cell]]
}

///|
fn Grid::new(width : Int, height : Int) -> Grid {
  let cells = Array::makei(height, fn(_) {
    Array::makei(width, fn(_) {
      { alive: false, next_state: false, neighbors: Array::new(capacity=8) }
    })
  })
  let grid = { width, height, cells }
  for y in 0..<height {
    for x in 0..<width {
      for dy in -1..=1 {
        for dx in -1..=1 {
          if dx == 0 && dy == 0 {
            continue
          }
          let ny = (y + dy + height) % height
          let nx = (x + dx + width) % width
          grid.cells[y][x].neighbors.push((nx, ny))
        }
      }
    }
  }
  grid
}

///|
fn Grid::next_generation(self : Grid) -> Unit {
  for y in 0..<self.height {
    for x in 0..<self.width {
      let next_state = self.cells[y][x].compute_next_state(self.cells)
      self.cells[y][x].next_state = next_state
    }
  }
  for row in self.cells {
    for cell in row {
      cell.alive = cell.next_state
    }
  }
}

///|
fn Grid::checksum(self : Grid) -> UInt {
  let mut alive = 0U
  let mut hash = 2166136261U
  for row in self.cells {
    for cell in row {
      let bit = if cell.alive { 1U } else { 0U }
      alive = alive + bit
      hash = (hash ^ bit) * 16777619U
    }
  }
  hash + alive
}

///|
fn main {
  last.val = 42
  let grid = Grid::new(width, height)
  for y in 0..<height {
    for x in 0..<width {
      if next_float(1.0) < 0.1 {
        grid.cells[y][x].alive = true
      }
    }
  }
  for _ in 0..<generations {
    grid.next_generation()
  }
  println(grid.checksum())
}
