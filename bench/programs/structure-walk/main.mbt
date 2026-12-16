// A validation walk over a struct's fields, each field carrying a list of
// rule facts. The Rust port stores facts as `&dyn Any` and finds each rule
// kind by downcasting while scanning the list; MoonBit has no Any, so a
// fact is an enum and `find` scans the list for the first fact of a kind.
// The walk is generic over its walker and each field's value type, as the
// Rust port's monomorphized `Walker::member`.

///|
enum Fact {
  Length(Int, Int)
  Prefix(String)
  Contains(String)
  Excludes(String)
  MinU8(Byte)
  MaxU8(Byte)
}

///|
enum Kind {
  KLength
  KPrefix
  KContains
  KExcludes
  KMinU8
  KMaxU8
} derive(Eq)

///|
fn Fact::kind(self : Fact) -> Kind {
  match self {
    Length(_, _) => KLength
    Prefix(_) => KPrefix
    Contains(_) => KContains
    Excludes(_) => KExcludes
    MinU8(_) => KMinU8
    MaxU8(_) => KMaxU8
  }
}

///|
fn find(facts : Array[Fact], kind : Kind) -> Fact? {
  for item in facts {
    if item.kind() == kind {
      return Some(item)
    }
  }
  None
}

///|
struct FieldInfo {
  name : String
  facts : Array[Fact]
}

///|
struct ValidationContext {
  mut errors : Int
}

///|
fn ValidationContext::reject(self : ValidationContext) -> Unit {
  self.errors = self.errors + 1
}

///|
trait ApplyFacts {
  apply_facts(Self, Array[Fact], ValidationContext) -> Unit
}

///|
impl ApplyFacts for String with apply_facts(self, facts, context) {
  if find(facts, KLength) is Some(Length(minimum, maximum)) {
    let size = self.length()
    if size < minimum || size > maximum {
      context.reject()
    }
  }
  if find(facts, KPrefix) is Some(Prefix(text)) && !self.has_prefix(text) {
    context.reject()
  }
  if find(facts, KContains) is Some(Contains(text)) && !self.contains(text) {
    context.reject()
  }
  if find(facts, KExcludes) is Some(Excludes(text)) && self.contains(text) {
    context.reject()
  }
}

///|
impl ApplyFacts for Byte with apply_facts(self, facts, context) {
  if find(facts, KMinU8) is Some(MinU8(value)) && self < value {
    context.reject()
  }
  if find(facts, KMaxU8) is Some(MaxU8(value)) && self > value {
    context.reject()
  }
}

///|
trait Walker {
  context(Self) -> ValidationContext
}

///|
struct ValidationWalker {
  context : ValidationContext
}

///|
impl Walker for ValidationWalker with context(self) {
  self.context
}

///|
fn[W : Walker, F : ApplyFacts] member(walker : W, field : FieldInfo, value : F) -> Unit {
  value.apply_facts(field.facts, walker.context())
}

///|
struct Signup {
  username : String
  email : String
  password : String
  age : Byte
}

///|
let signup_fields : Array[FieldInfo] = [
  { name: "username", facts: [Length(3, 40), Prefix("user_"), Excludes("admin")] },
  { name: "email", facts: [Length(5, 120), Contains("@")] },
  { name: "password", facts: [Length(12, 256)] },
  { name: "age", facts: [MinU8(18), MaxU8(130)] },
]

///|
fn[W : Walker] Signup::walk(self : Signup, walker : W) -> Unit {
  member(walker, signup_fields[0], self.username)
  member(walker, signup_fields[1], self.email)
  member(walker, signup_fields[2], self.password)
  member(walker, signup_fields[3], self.age)
}

///|
fn validate(value : Signup) -> Int {
  let walker = { context: { errors: 0 } }
  value.walk(walker)
  walker.context.errors
}

///|
fn main {
  let values : Array[Signup] = [
    { username: "user_alice", email: "alice@example.com", password: "correct-horse-battery", age: 42 },
    { username: "x", email: "missing-at", password: "short", age: 12 },
    { username: "user_admin", email: "@x", password: "long-enough-password", age: 200 },
    { username: "guest_user", email: "guest@example.com", password: "another-long-password", age: 18 },
  ]
  let controls = [validate(values[0]), validate(values[1]), validate(values[2]), validate(values[3])]
  guard controls == [0, 5, 3, 1] else { abort("validation controls disagree") }
  let mut checksum = 0
  for _ in 0..<87_500 {
    checksum = checksum + validate(values[0])
    checksum = checksum + validate(values[1])
    checksum = checksum + validate(values[2])
    checksum = checksum + validate(values[3])
  }
  println(checksum)
}
