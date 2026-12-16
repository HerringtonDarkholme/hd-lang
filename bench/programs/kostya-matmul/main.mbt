// kostya matmul: the Rust port's matrix generation, transpose and ijk
// accumulation over row arrays.

///|
fn new_mat(x : Int, y : Int) -> Array[Array[Double]] {
  Array::makei(x, fn(_) { Array::make(y, 0.0) })
}

///|
fn mat_gen(n : Int, seed : Double) -> Array[Array[Double]] {
  let m = new_mat(n, n)
  let tmp = seed / n.to_double() / n.to_double()
  for i in 0..<n {
    let row = m[i]
    for j in 0..<n {
      let fi = i.to_double()
      let fj = j.to_double()
      row[j] = tmp * (fi - fj) * (fi + fj)
    }
  }
  m
}

///|
fn mat_mul(a : Array[Array[Double]], b : Array[Array[Double]]) -> Array[Array[Double]] {
  let m = a.length()
  let n = a[0].length()
  let p = b[0].length()
  let b2 = new_mat(n, p)
  for i in 0..<b.length() {
    let row = b[i]
    for j in 0..<row.length() {
      b2[j][i] = row[j]
    }
  }
  let c = new_mat(m, p)
  for i in 0..<m {
    let ci = c[i]
    let a_row = a[i]
    for j in 0..<p {
      let b2j = b2[j]
      let mut acc = 0.0
      for k in 0..<n {
        acc = acc + a_row[k] * b2j[k]
      }
      ci[j] = acc
    }
  }
  c
}

///|
fn calc(n : Int) -> Double {
  let size = n / 2 * 2
  let a = mat_gen(size, 1.0)
  let b = mat_gen(size, 2.0)
  let c = mat_mul(a, b)
  c[size / 2][size / 2]
}

///|
/// `x` with six decimals, as Rust's `{:.6}` prints it.
fn fixed6(x : Double) -> String {
  let scaled = (x.abs() * 1000000.0).round().to_int64()
  let whole = scaled / 1000000L
  let frac = (scaled % 1000000L).to_string()
  let sign = if x < 0.0 && scaled != 0L { "-" } else { "" }
  "\{sign}\{whole}.\{"0".repeat(6 - frac.length())}\{frac}"
}

///|
fn main {
  let args = @env.args()
  let n = if args.length() > 1 {
    @string.parse_int(args[1]) catch { _ => 100 }
  } else {
    100
  }
  let left = calc(101)
  let right = -18.67
  guard (left - right).abs() <= 0.1 else { abort("\{left} != \{right}") }
  println(fixed6(calc(n)))
}
