// string-build: append 1.5M pieces to one string. Prints its length.

///|
let n : Int32 = 100_000

///|
fn main {
  let out = StringBuilder()
  for i in 0..<n {
    out.write_string("part-\{i};")
  }
  let text = out.to_string()
  if text.length() != 1_088_890 { abort("wrong string length") }
}
