# Standard Library: The Bar And The Convention

Status: the redesign of `lib/std` against the #350 bar is applied. The
spec under `spec/std/` and `lib/std` are the record of what std does. Std
API choices are the orchestrator's to make (owner, 2026-10-20);
language-tier changes, intrinsics and host hooks still go to the owner.
Open std work is on its issues (#2835, #2836, #2844).

## The Bar

The owner's eight principles for #350:

1. The library has the batteries a common program needs.
2. It follows the designs that Go, Effect and Rust prove.
3. It uses hd's own features: capabilities in requirement rows, `!` only
   where a call can suspend, `Result` and `?`, derive, and providers
   swapped in tests.
4. The common 80% is ergonomic, judged by realistic programs, not
   one-liners.
5. It is built from composable atoms, never a function that fixes one
   combination of options.
6. Its designs are stress-tested for correctness.
7. Its built-ins are fast, with no naive algorithm and no cost that an
   implementation cannot remove later.
8. Strongly typed interfaces by default; untyped APIs may provide an
   escape hatch. The default path reads outside data into the program's
   own types through derive and makes invalid states unrepresentable; a
   string-keyed layer (a dynamic `Json`, regex groups by name) stays
   public beneath it.

Correctness, ergonomics and usability come first in the order of work;
tuning waits, but no design may force a cost.

## The Shared Convention

Every I/O module follows one shape:

- **Builder.** A plain data value that does no I/O, from `Type::new(...)`
  or a named constructor such as `Request::get(url)`. Setters are bare
  nouns (`header`, `arg`, `timeout`), take `&mut self`, change the value
  in place and return `&mut Type`, so calls chain. `with_x` names a copy of
  an immutable value with one part replaced (`Path.with_extension`);
  `set_x` is only for a live handle's setting (`TcpStream.set_timeout`).
- **Terminal.** One bang method per builder does the I/O and names the
  capability in its row (`Request.send!`, `Command.run!`). `Command.run!`
  returns `.Err(Exited(output))` for a non-zero exit. `Request.send!`
  returns the response whatever its status; `response.ok()` and the
  `get!`/`post!` shortcuts turn 4xx and 5xx into `.Err(.Status(response))`,
  as reqwest's `error_for_status` does.
- **Accessors.** Stored data is a public field (`response.status`); a
  method exists only when it computes (`response.text()`). `to_x` builds a
  new value, `as_x` reads one cheaply, `Type::parse(text)` reads text.
  There is no `into_x`.
- **Typed by default.** Outside data reads into the program's own type
  (`response.json::[T]()`, `Options::parse_args()`, `env_as::[T](name)`);
  outgoing values go through `Serialize` (`request.json(value)`,
  `request.form(value)`). The string-keyed form stays public beneath:
  `Parsed.value(name)`, `response.header(name)`, `env(name)`.
- **Free functions.** One per host-trait method that starts work, named as
  the method (`read_text!`, `connect!`), so a program need not write
  `$.use`. None fixes a combination of options.
- **Errors.** One enum per module, `XError`. Variants name their subject
  (`NotFound(path)`); every module has `NotGranted(subject)` and
  `Other(message)`; each implements `Eq`, `Debug`, `Display` and `Error`.
- **Test providers.** The prefixes `Scripted`, `Memory`, `Manual` and
  `Seeded`, beside their trait. A `Scripted` provider starts empty with
  `new()`; `reply(key, result)` queues an answer per key, the last one
  repeating; `received()` lists what it was asked, in order.
- **Cost.** A setter copies nothing and appends in O(1) amortized. An
  accessor copies the payload at most once, and only to convert it.
  Strings are immutable UTF-8, built with `StringBuilder`. A design may
  buffer a whole body only where a streaming terminal can later sit beside
  it unchanged (the streaming proposal: git history at d86c6e1ae, `docs/future-work/STREAMING_DESIGN.md`).
