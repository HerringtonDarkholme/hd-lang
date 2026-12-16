// plb2 sudoku: Dancing-links-style exact cover over 324 constraints and
// 729 rows, solving the hard20 set twelve times. The tables are flat
// FixedArrays: r[c * 9 + k] and c[r * 4 + k], as the Rust port's
// [[u16; 9]; 324] and [[u16; 4]; 729]. sc holds u8 counts; additions wrap
// at 256 as Rust's u8 arithmetic does.

///|
struct Sudoku {
  r : FixedArray[Int]
  c : FixedArray[Int]
}

///|
fn Sudoku::new() -> Sudoku {
  let s = { r: FixedArray::make(324 * 9, 0), c: FixedArray::make(729 * 4, 0) }
  let nr = FixedArray::make(324, 0)
  let mut r = 0
  for i in 0..<9 {
    for j in 0..<9 {
      for k in 0..<9 {
        s.c[r * 4] = 9 * i + j
        s.c[r * 4 + 1] = (i / 3 * 3 + j / 3) * 9 + k + 81
        s.c[r * 4 + 2] = 9 * i + k + 162
        s.c[r * 4 + 3] = 9 * j + k + 243
        r = r + 1
      }
    }
  }
  for r in 0..<729 {
    for c2 in 0..<4 {
      let k = s.c[r * 4 + c2]
      s.r[k * 9 + nr[k]] = r
      nr[k] = nr[k] + 1
    }
  }
  s
}

///|
struct Best {
  mut min : Int
  mut min_c : Int
}

///|
fn Sudoku::forward(
  self : Sudoku,
  sr : FixedArray[Int],
  sc : FixedArray[Int],
  c : Int,
  best : Best,
) -> Unit {
  for k in 0..<9 {
    let rr = self.r[c * 9 + k]
    sr[rr] = sr[rr] + 1
    if sr[rr] == 1 {
      for m in 0..<4 {
        let cc = self.c[rr * 4 + m]
        sc[cc] = (sc[cc] - 1) & 255
        if sc[cc] < best.min {
          best.min = sc[cc]
          best.min_c = cc
        }
      }
    }
  }
}

///|
fn Sudoku::revert(self : Sudoku, sr : FixedArray[Int], sc : FixedArray[Int], c : Int) -> Unit {
  for k in 0..<9 {
    let rr = self.r[c * 9 + k]
    sr[rr] = sr[rr] - 1
    if sr[rr] == 0 {
      for m in 0..<4 {
        let i = self.c[rr * 4 + m]
        sc[i] = (sc[i] + 1) & 255
      }
    }
  }
}

///|
fn Sudoku::update(
  self : Sudoku,
  sr : FixedArray[Int],
  sc : FixedArray[Int],
  r : Int,
  v : Int,
) -> Int {
  let best = { min: 10, min_c: 0 }
  for m in 0..<4 {
    let i = self.c[r * 4 + m]
    sc[i] = (sc[i] + (v << 7)) & 255
  }
  for m in 0..<4 {
    let c = self.c[r * 4 + m]
    if v > 0 {
      self.forward(sr, sc, c, best)
    } else {
      self.revert(sr, sc, c)
    }
  }
  (best.min << 16) | best.min_c
}

///|
struct Checksum {
  mut hash : UInt
  mut solutions : Int
}

///|
fn Checksum::solution(self : Checksum, digits : FixedArray[Int]) -> Unit {
  self.solutions = self.solutions + 1
  for byte in digits {
    self.hash = (self.hash ^ byte.reinterpret_as_uint()) * 16777619U
  }
}

///|
fn Sudoku::solve(self : Sudoku, inp : String, checksum : Checksum) -> Unit {
  let sc = FixedArray::make(324, 9)
  let sr = FixedArray::make(729, 0)
  let cr = FixedArray::make(81, -1)
  let cc = FixedArray::make(81, -1)
  let s8 = FixedArray::make(81, 48)
  let mut hints = 0
  for i in 0..<81 {
    let c = inp.unsafe_get(i).to_int()
    if c >= '1'.to_int() && c <= '9'.to_int() {
      let digit = c - '1'.to_int()
      let _ = self.update(sr, sc, i * 9 + digit, 1)
      hints = hints + 1
      s8[i] = c
    }
  }
  let mut i = 0
  let mut dir = 1
  let mut cand = 10 << 16
  while true {
    while i >= 0 && i < 81 - hints {
      if dir == 1 {
        let mut min = cand >> 16
        cc[i] = cand & 0xffff
        if min > 1 {
          for c in 0..<324 {
            if sc[c] < min {
              min = sc[c]
              cc[i] = c
              if min <= 1 {
                break
              }
            }
          }
        }
        if min == 0 || min == 10 {
          cr[i] = -1
          i = i - 1
          dir = -1
        }
      }
      let c = cc[i]
      if dir == -1 && cr[i] >= 0 {
        let _ = self.update(sr, sc, self.r[c * 9 + cr[i]], -1)
      }
      let mut r2 = cr[i] + 1
      while r2 < 9 && sr[self.r[c * 9 + r2]] != 0 {
        r2 = r2 + 1
      }
      if r2 < 9 {
        cand = self.update(sr, sc, self.r[c * 9 + r2], 1)
        cr[i] = r2
        i = i + 1
        dir = 1
      } else {
        cr[i] = -1
        i = i - 1
        dir = -1
      }
    }
    if i < 0 {
      break
    }
    for j in 0..<i {
      let r = self.r[cc[j] * 9 + cr[j]]
      s8[r / 9] = r % 9 + '1'.to_int()
    }
    checksum.solution(s8)
    i = i - 1
    dir = -1
  }
}

///|
let repeats : Int = 12

///|
fn main {
  let hard20 = [
    "..............3.85..1.2.......5.7.....4...1...9.......5......73..2.1........4...9",
    ".......12........3..23..4....18....5.6..7.8.......9.....85.....9...4.5..47...6...",
    ".2..5.7..4..1....68....3...2....8..3.4..2.5.....6...1...2.9.....9......57.4...9..",
    "........3..1..56...9..4..7......9.5.7.......8.5.4.2....8..2..9...35..1..6........",
    "12.3....435....1....4........54..2..6...7.........8.9...31..5.......9.7.....6...8",
    "1.......2.9.4...5...6...7...5.9.3.......7.......85..4.7.....6...3...9.8...2.....1",
    ".......39.....1..5..3.5.8....8.9...6.7...2...1..4.......9.8..5..2....6..4..7.....",
    "12.3.....4.....3....3.5......42..5......8...9.6...5.7...15..2......9..6......7..8",
    "..3..6.8....1..2......7...4..9..8.6..3..4...1.7.2.....3....5.....5...6..98.....5.",
    "1.......9..67...2..8....4......75.3...5..2....6.3......9....8..6...4...1..25...6.",
    "..9...4...7.3...2.8...6...71..8....6....1..7.....56...3....5..1.4.....9...2...7..",
    "....9..5..1.....3...23..7....45...7.8.....2.......64...9..1.....8..6......54....7",
    "4...3.......6..8..........1....5..9..8....6...7.2........1.27..5.3....4.9........",
    "7.8...3.....2.1...5.........4.....263...8.......1...9..9.6....4....7.5...........",
    "3.7.4...........918........4.....7.....16.......25..........38..9....5...2.6.....",
    "........8..3...4...9..2..6.....79.......612...6.5.2.7...8...5...1.....2.4.5.....3",
    ".......1.4.........2...........5.4.7..8...3....1.9....3..4..2...5.1........8.6...",
    ".......12....35......6...7.7.....3.....4..8..1...........12.....8.....4..5....6..",
    "1.......2.9.4...5...6...7...5.3.4.......6........58.4...2...6...3...9.8.7.......1",
    ".....1.2.3...4.5.....6....7..2.....1.8..9..3.4.....8..5....2....9..3.4....67.....",
  ]
  let solver = Sudoku::new()
  let checksum = { hash: 2166136261U, solutions: 0 }
  for _ in 0..<repeats {
    for puzzle in hard20 {
      solver.solve(puzzle, checksum)
    }
  }
  guard checksum.solutions == 20 * repeats else { abort("solutions") }
  println("\{checksum.solutions} \{checksum.hash}")
}
