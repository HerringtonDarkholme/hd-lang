// kostya/benchmarks Brainfuck: a recursive parser into nested op arrays
// and a recursive interpreter over a growing tape. MoonBit's core has no
// file reader, so the pinned bench.b (220 bytes) is embedded below; the
// other ports read the same bytes from the file named on the command line.

///|
enum Op {
  Dec
  Inc
  Prev
  Next
  Print
  Loop(Array[Op])
}

///|
struct Tape {
  mut pos : Int
  mut tape : Array[Int]
}

///|
fn Tape::current_cell(self : Tape) -> Int {
  self.tape.unsafe_get(self.pos)
}

///|
fn Tape::inc(self : Tape, x : Int) -> Unit {
  self.tape.unsafe_set(self.pos, self.tape.unsafe_get(self.pos) + x)
}

///|
fn Tape::prev(self : Tape) -> Unit {
  self.pos = self.pos - 1
}

///|
fn Tape::next(self : Tape) -> Unit {
  self.pos = self.pos + 1
  if self.pos >= self.tape.length() {
    let grown = Array::make(self.pos * 2, 0)
    for i in 0..<self.tape.length() {
      grown[i] = self.tape[i]
    }
    self.tape = grown
  }
}

///|
struct Printer {
  mut sum1 : Int
  mut sum2 : Int
}

///|
fn Printer::print(self : Printer, n : Int) -> Unit {
  self.sum1 = (self.sum1 + n) % 255
  self.sum2 = (self.sum2 + self.sum1) % 255
}

///|
fn Printer::checksum(self : Printer) -> Int {
  (self.sum2 << 8) | self.sum1
}

///|
fn run(program : Array[Op], tape : Tape, printer : Printer) -> Unit {
  for op in program {
    match op {
      Dec => tape.inc(-1)
      Inc => tape.inc(1)
      Prev => tape.prev()
      Next => tape.next()
      Print => printer.print(tape.current_cell())
      Loop(body) =>
        while tape.current_cell() > 0 {
          run(body, tape, printer)
        }
    }
  }
}

///|
struct Source {
  code : String
  mut at : Int
}

///|
fn parse(src : Source) -> Array[Op] {
  let buf = []
  while src.at < src.code.length() {
    let c = src.code.unsafe_get(src.at)
    src.at = src.at + 1
    match c {
      '-' => buf.push(Dec)
      '+' => buf.push(Inc)
      '<' => buf.push(Prev)
      '>' => buf.push(Next)
      '.' => buf.push(Print)
      '[' => buf.push(Loop(parse(src)))
      ']' => break
      _ => continue
    }
  }
  buf
}

///|
fn run_program(code : String, printer : Printer) -> Unit {
  let ops = parse({ code, at: 0 })
  run(ops, { pos: 0, tape: [0] }, printer)
}

///|
fn verify() -> Unit {
  let source = "++++++++[>++++[>++>+++>+++>+<<<<-]>+>+>->>+[<]<-]>>.>---.+++++++..+++.>>.<-.<.+++.------.--------.>>+.>++."
  let left : Printer = { sum1: 0, sum2: 0 }
  run_program(source, left)
  let right : Printer = { sum1: 0, sum2: 0 }
  for c in "Hello World!\n" {
    right.print(c.to_int())
  }
  guard left.checksum() == right.checksum() else { abort("verify") }
}

///|
let bench_b : String =
  #| Benchmark brainf*ck program
  #|>++[<+++++++++++++>-]<[[>+>+<<-]>[<+>-]++++++++
  #|[>++++++++<-]>.[-]<<>++++++++++[>++++++++++[>++
  #|++++++++[>++++++++++[>++++++++++[>++++++++++[>+
  #|+++++++++[-]<-]<-]<-]<-]<-]<-]<-]++++++++++.
  #|  

///|
fn main {
  verify()
  let printer : Printer = { sum1: 0, sum2: 0 }
  run_program(bench_b, printer)
  println("Output checksum: \{printer.checksum()}")
}
