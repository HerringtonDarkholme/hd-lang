///|
fn build(n : Int32) -> String {
  let mut out = ""
  for _ in 0..<n {
    out = out + "abcdefgh"
  }
  out
}

///|
fn main {
  if build(66000).length() != 528000 { abort("bad string length") }
}
