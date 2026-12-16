// Regex over a generated request log: addresses by a class pattern (each
// match in turn), slow requests line by line, ids replaced, and one
// capture-group search per error line. Uses moonbitlang/regexp 0.3.7,
// MoonBit's official regex engine (a Pike VM after Russ Cox's design).
// It has no find_iter or replace_all, so both loop over `execute`, as the
// package's README shows.

///|
fn compiled(pattern : String) -> @regexp.Regexp {
  @regexp.compile(pattern) catch {
    e => abort("pattern: \{e}")
  }
}

///|
fn main {
  let log = StringBuilder()
  for row in 0..<30000 {
    let level = if row % 23 == 0 {
      "ERROR"
    } else if row % 7 == 0 {
      "WARN"
    } else {
      "INFO"
    }
    log.write_string(
      "2026-11-22T\{10 + row % 12}:\{10 + row % 50}:\{10 + row % 49} \{level} user\{row % 977}@mail\{row % 13}.example.com GET /api/v\{row % 3}/items/\{row * 31 % 100000} took \{row * 7 % 1500}ms\n",
    )
  }
  let text = log.to_string()
  let addresses = compiled("[a-z0-9.]+@[a-z0-9]+\\.example\\.com")
  let slow = compiled("took [0-9][0-9][0-9][0-9]ms")
  let ids = compiled("/items/[0-9]+")
  let who = compiled("ERROR user([0-9]+)@mail([0-9]+)")
  let mut sum = 0
  let mut rest = text.view()
  while true {
    let found = addresses.execute(rest)
    if !found.matched() {
      break
    }
    sum = sum + found.get(0).unwrap().length()
    rest = found.after()
  }
  let mut slow_lines = 0
  let mut error_users = 0
  for line in text.split("\n") {
    if line.is_empty() {
      continue
    }
    if slow.match_(line) is Some(_) {
      slow_lines = slow_lines + 1
    }
    if who.match_(line) is Some(groups) {
      let results = groups.results()
      let user = @string.parse_int(results[1].unwrap()) catch { _ => abort("number") }
      let mail = @string.parse_int(results[2].unwrap()) catch { _ => abort("number") }
      error_users = error_users + user * 13 + mail
    }
  }
  let masked = StringBuilder()
  let mut rest = text.view()
  while true {
    let found = ids.execute(rest)
    if !found.matched() {
      masked.write_view(rest)
      break
    }
    masked.write_view(found.before())
    masked.write_string("/items/:id")
    rest = found.after()
  }
  println("\{sum} \{slow_lines} \{error_users} \{masked.to_string().length()}")
}
