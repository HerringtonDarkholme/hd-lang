// Parse and evaluate arithmetic: recursive enum trees, match, and error
// propagation. The same recursive-descent parser over an array of chars as
// the Rust port, with boxed-by-reference Expr nodes. MoonBit propagates
// errors with `raise`, as Rust's `?` on Result; each error carries a
// static string.

///|
suberror ExprError {
  ExprError(String)
}

///|
enum Expr {
  Number(Int64)
  Binary(Char, Expr, Expr)
}

///|
struct Parser {
  chars : Array[Char]
  mut at : Int
}

///|
fn Parser::whitespace(self : Parser) -> Unit {
  while self.at < self.chars.length() && self.chars[self.at].is_whitespace() {
    self.at = self.at + 1
  }
}

///|
fn Parser::atom(self : Parser) -> Expr raise ExprError {
  self.whitespace()
  if self.at == self.chars.length() {
    raise ExprError("expected a value")
  }
  let c = self.chars[self.at]
  if c == '(' {
    self.at = self.at + 1
    let value = self.expression()
    self.whitespace()
    if self.at == self.chars.length() || self.chars[self.at] != ')' {
      raise ExprError("expected a closing parenthesis")
    }
    self.at = self.at + 1
    return value
  }
  if c == '-' {
    self.at = self.at + 1
    return Binary('-', Number(0L), self.atom())
  }
  if !c.is_ascii_digit() {
    raise ExprError("expected a number")
  }
  let mut value = 0L
  while self.at < self.chars.length() && self.chars[self.at].is_ascii_digit() {
    value = value * 10L + (self.chars[self.at].to_int() - '0'.to_int()).to_int64()
    self.at = self.at + 1
  }
  Number(value)
}

///|
fn Parser::term(self : Parser) -> Expr raise ExprError {
  let mut left = self.atom()
  while true {
    self.whitespace()
    if self.at == self.chars.length() {
      break
    }
    let op = self.chars[self.at]
    if op != '*' && op != '/' {
      break
    }
    self.at = self.at + 1
    let right = self.atom()
    left = Binary(op, left, right)
  }
  left
}

///|
fn Parser::expression(self : Parser) -> Expr raise ExprError {
  let mut left = self.term()
  while true {
    self.whitespace()
    if self.at == self.chars.length() {
      break
    }
    let op = self.chars[self.at]
    if op != '+' && op != '-' {
      break
    }
    self.at = self.at + 1
    let right = self.term()
    left = Binary(op, left, right)
  }
  left
}

///|
fn parse(text : String) -> Expr raise ExprError {
  let parser : Parser = { chars: text.iter().collect(), at: 0 }
  let root = parser.expression()
  parser.whitespace()
  if parser.at != parser.chars.length() {
    raise ExprError("unexpected trailing input")
  }
  root
}

///|
fn evaluate(node : Expr) -> Int64 raise ExprError {
  match node {
    Number(value) => value
    Binary(op, left, right) => {
      let a = evaluate(left)
      let b = evaluate(right)
      match op {
        '+' => a + b
        '-' => a - b
        '*' => a * b
        '/' => if b == 0L { raise ExprError("division by zero") } else { a / b }
        _ => raise ExprError("unknown operator")
      }
    }
  }
}

///|
fn main {
  let inputs = [
    "(12 + 7) * (31 - 4) / 3", "91 - (8 * 7) + 6 * (5 + 4)", "-(17 + 9) * 3 + 400 / 8",
    "3 * (2 + (11 - 4) * 5) - 18", "100 / (3 - 3)", "7 + (2 * 9",
  ]
  let mut total = 0L
  let mut errors = 0
  for round in 0..<252000 {
    let text = if round % 1000 == 0 {
      inputs[5]
    } else if round % 1000 == 1 {
      inputs[4]
    } else {
      inputs[round % 4]
    }
    let tree = parse(text) catch {
      _ => {
        errors = errors + 1
        continue
      }
    }
    for _ in 0..<16 {
      let value = evaluate(tree) catch {
        _ => {
          errors = errors + 1
          continue
        }
      }
      total = total + value
    }
  }
  println("\{total} \{errors}")
}
