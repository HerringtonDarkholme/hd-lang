# Module `std.ops`

Operators, indexing, ranges, defaults and cleanup guards: the traits behind the language's syntax.

std.ops.NumSuffix  pub struct NumSuffix[F]  The marker of a suffix function, written `@num_suffix`: with it, the literal `12px` is the call `px(12)`.
std.ops.num_suffix  pub fn num_suffix[N < Num, R, $ Q]() -> NumSuffix[fn(N) -> R $ Q]  Returns the `@num_suffix` marker for a suffix function of that signature.
std.ops.StrPrefix  pub struct StrPrefix[F]  The marker of a prefix function, written `@str_prefix`: with it, the string `sql"... $id"` is the call `sql(t)`, where `t` is a `std.ops.Template` of its text and values.
std.ops.str_prefix  pub fn str_prefix[T, R, $ Q]() -> StrPrefix[fn(Template[T]) -> R $ Q]  Returns the `@str_prefix` marker for a prefix function of that signature.
std.ops.Template  pub struct Template[T]  The argument of a prefix function: a prefixed string's text pieces and the values interpolated between them.
std.ops.Add  pub trait Add[Rhs = Self]  The `+` operator: `a + b` calls `Add::add(a, b)`.
std.ops.Sub  pub trait Sub[Rhs = Self]  The trait of the binary `-` operator: `a - b` is the call `Sub::sub(a, b)`.
std.ops.Mul  pub trait Mul[Rhs = Self]  The trait of the `*` operator: `a * b` is the call `Mul::mul(a, b)`.
std.ops.Div  pub trait Div[Rhs = Self]  The trait of the `/` operator: `a / b` is the call `Div::div(a, b)`.
std.ops.Rem  pub trait Rem[Rhs = Self]  The trait of the `%` operator: `a % b` is the call `Rem::rem(a, b)`.
std.ops.Neg  pub trait Neg  The unary `-` operator: `-a` calls `Neg::neg(a)`.
std.ops.BitAnd  pub trait BitAnd[Rhs = Self]  The trait of the `&` operator: `a & b` is the call `BitAnd::bitand(a, b)`.
std.ops.BitOr  pub trait BitOr[Rhs = Self]  The trait of the `|` operator: `a | b` is the call `BitOr::bitor(a, b)`.
std.ops.BitXor  pub trait BitXor[Rhs = Self]  The trait of the `^` operator: `a ^ b` is the call `BitXor::bitxor(a, b)`.
std.ops.Not  pub trait Not  The trait of the `!` operator: `!a` is the call `Not::not(a)`.
std.ops.Shl  pub trait Shl[Rhs = Self]  The trait of the `<<` operator: `a << b` is the call `Shl::shl(a, b)`.
std.ops.Shr  pub trait Shr[Rhs = Self]  The trait of the `>>` operator: `a >> b` is the call `Shr::shr(a, b)`.
std.ops.Index  pub trait Index[K]  The `r[k]` read: it lends the element at key `k`.
std.ops.IndexMut  pub trait IndexMut[K] < Index[K]  Mutable access for `r[k]`: it lends a place that `&mut r[k]` and compound assignment write.
std.ops.IndexSet  pub trait IndexSet[K, V]  The `r[k] = v` assignment, for a container that stores a value under a key.
std.ops.Apply  pub trait Apply  Calling a value: `v()` calls `Apply::apply(v)`.
std.ops.Update  pub trait Update[V]  Assigning to a call: `v() = x` calls `Update::update(v, x)`.
std.ops.Disposable  pub trait Disposable[$ R = $()]  A value that releases what it holds when a `using` binding of it ends.
std.ops.AsyncDisposable  pub trait AsyncDisposable[$ R = $()]  Like `std.ops.Disposable`, for cleanup that may suspend; `using!` calls `std.ops.AsyncDisposable.dispose`.
std.ops.AutoClosing  pub trait AutoClosing  Marks a guard that an `@auto_closing` function, such as `std.ops.defer`, registers at once.
std.ops.DeferGuard  pub struct DeferGuard[F < FnMut() -> void $ R & 'a, $ R, 'a]  The guard `std.ops.defer` returns; its action runs when the calling scope exits.
std.ops.defer  pub fn defer[F < FnMut() -> void $ R & 'a, $ R, 'a](action: F) -> DeferGuard[F, $ R, 'a]  Runs `action` when the calling scope exits, however it exits.
std.ops.ScopeGuard  pub struct ScopeGuard[F < FnMut() -> void $ R & 'a, $ R, 'a]  A guard that runs its action when a `using` binding of it ends.
std.ops.on_exit  pub fn on_exit[F < FnMut() -> void $ R & 'a, $ R, 'a](action: F) -> ScopeGuard[F, $ R, 'a]  Returns a guard that runs `action` when a `using` binding of it ends.
std.ops.Range  pub struct Range[T]  The range `a..b` or `a..=b`: a start and an end.
std.ops.RangeFrom  pub struct RangeFrom[T]  The range `a..`: a start and no end.
std.ops.RangeTo  pub struct RangeTo[T]  The range `..b` or `..=b`: an end and no start; it slices from the beginning.
std.ops.RangeFull  pub struct RangeFull  The range `..`: the whole extent, as in `list[..]`.
std.ops.RangeIter  pub struct RangeIter[T]  The cursor of a range's `into_iter`: the integers from its start up to its end.
std.ops.RangeFromIter  pub struct RangeFromIter[T]  The cursor of an `a..` range's `into_iter`: the integers from its start on, with no end.
std.ops.RangeStepBy  pub struct RangeStepBy[T]  The lazy cursor of `std.ops.Range.step_by`: one value every `step` integers.
std.ops.RangeFromStepBy  pub struct RangeFromStepBy[T]  The lazy cursor of `std.ops.RangeFrom.step_by`, retaining unbounded overflow rules.
std.ops.Default  pub trait Default  A type's default value, which `T::default()` returns.
std.ops.DefaultVariant  pub struct DefaultVariant  The `@default` variant marker's fact type: `@default` on a variant attaches `default()`.
std.ops.default  pub fn default() -> DefaultVariant  The marker function of `@default`: it attaches a `std.ops.DefaultVariant` fact to the variant.
std.ops.Tuple  pub trait Tuple  The marker of every tuple type, `()` and `(A,)` included.
std.ops.FnMut  pub trait FnMut[I < Tuple, O, $ R = $()]  Every function value: callable, and allowed to change what it captured.
std.ops.Fn  pub trait Fn[I < Tuple, O, $ R = $()] < FnMut[I, O, $ R]  A function value that changes none of its captures; it can be called through a shared reference.
std.ops.Copy  pub trait Copy  Marks a type whose values copy.
std.ops.Clone  pub trait Clone  A type whose values `clone` duplicates.
