// kostya base64: the Rust port's workload on MoonBit's standard
// base64 encoder and decoder (moonbitlang/core/encoding/base64).

///|
fn arg(index : Int, default : Int) -> Int {
  let args = @env.args()
  if index < args.length() {
    @string.parse_int(args[index]) catch { _ => default }
  } else {
    default
  }
}

///|
fn main raise {
  let str_size = arg(1, 131_072)
  let tries = arg(2, 8192)
  for pair in [("hello", "aGVsbG8="), ("world", "d29ybGQ=")] {
    let (src, dst) = pair
    let encoded = @base64.encode(@utf8.encode(src))
    guard encoded == dst else { abort("encode \{src}") }
    let decoded = @utf8.decode(@base64.decode(dst))
    guard decoded == src else { abort("round trip \{src}") }
  }
  let input = Bytes::make(str_size, b'a')
  let output = @base64.encode(input)
  let _ = @base64.decode(output)
  let mut sum_encoded = 0L
  for _ in 0..<tries {
    sum_encoded += @base64.encode(input).length().to_int64()
  }
  let mut sum_decoded = 0L
  for _ in 0..<tries {
    sum_decoded += @base64.decode(output).length().to_int64()
  }
  println(sum_encoded)
  println(sum_decoded)
}
