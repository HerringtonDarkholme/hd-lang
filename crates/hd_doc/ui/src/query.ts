// The one query parser and matcher (HD_DOC.md I3), shared by global search
// and the local filters. A plain query matches names. Structural matching
// starts only with explicit syntax: `impl Trait`, `fn!`, or a top-level
// `->` between an input pattern and an output pattern.
//
// Structural matching uses resolved types when available. It substitutes type
// variables on both sides: a single capital letter in the query, and a
// callable's own generics. The owner's parameters (`T` of `List[T]`) are
// fixed by the receiver, so only a query variable names them. A bounded
// generic is known only by its bounds, so a pattern must match one of them
// (`Iterable[T]` matches `I < Iterable[T]`, `List[T]` does not); an
// unbounded one stands for any concrete type, but not for a structure the
// query spells out with its own variables. Unification is one substitution
// with an occurs check. It does not resolve type identities across modules
// or solve trait obligations.

export type Query =
  | { kind: "empty" }
  | { kind: "name"; text: string; suspending: boolean }
  | { kind: "impl"; trait: string }
  | { kind: "type"; suspending: boolean; input: string; output: string };

export interface Candidate {
  /** Short name, such as `push`. */
  name: string;
  /** Qualified name, such as `List.push` or `std.collections.List`. */
  qualified: string;
  /** Signature text of a callable. */
  sig?: string;
  /** The type `self` stands for. */
  self?: string;
  /** The implementation header the candidate belongs to or is. */
  impl?: string;
  trait?: string;
  /** From the compiler: whether the callable suspends. */
  suspending?: boolean;
  /** From the compiler: the input types, receiver first, and the result type. */
  inputs?: string[];
  output?: string;
}

/** The index of the first `->` outside brackets, or -1. */
function topArrow(text: string): number {
  let depth = 0;
  for (let i = 0; i < text.length - 1; i++) {
    const ch = text[i];
    if (ch === "(" || ch === "[") {
      depth++;
    } else if (ch === ")" || ch === "]") {
      depth--;
    } else if (depth === 0 && ch === "-" && text[i + 1] === ">") {
      return i;
    }
  }
  return -1;
}

export function parseQuery(input: string): Query {
  let text = input.trim().replace(/^std\./, "");
  if (!text) {
    return { kind: "empty" };
  }
  const impl = /^impl\s+(.+)$/.exec(text);
  if (impl) {
    return { kind: "impl", trait: impl[1]!.replace(/\s+/g, "") };
  }
  let suspending = false;
  if (text.startsWith("fn!")) {
    suspending = true;
    text = text.slice(3).trim();
  }
  const arrow = topArrow(text);
  if (arrow >= 0) {
    return {
      kind: "type",
      suspending,
      input: text.slice(0, arrow).trim(),
      output: text.slice(arrow + 2).trim(),
    };
  }
  if (suspending && !text) {
    return { kind: "type", suspending, input: "", output: "" };
  }
  return { kind: "name", text: text.toLowerCase(), suspending };
}

/** Splits at top-level occurrences of `sep`. */
function splitTop(text: string, sep = ","): string[] {
  const out: string[] = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    if (ch === "(" || ch === "[") {
      depth++;
    } else if (ch === ")" || ch === "]") {
      depth--;
    } else if (ch === sep && depth === 0) {
      out.push(text.slice(start, i).trim());
      start = i + 1;
    }
  }
  const last = text.slice(start).trim();
  if (last) {
    out.push(last);
  }
  return out;
}

/** The text from `open` to its matching close, exclusive, and the end index. */
function group(text: string, open: number): [string, number] {
  let depth = 0;
  for (let i = open; i < text.length; i++) {
    const ch = text[i];
    if (ch === "(" || ch === "[") {
      depth++;
    } else if (ch === ")" || ch === "]") {
      depth--;
      if (depth === 0) {
        return [text.slice(open + 1, i), i + 1];
      }
    }
  }
  return [text.slice(open + 1), text.length];
}

interface Shape {
  inputs: string[];
  output: string;
  vars: Vars;
  suspending: boolean;
}

/**
 * Each declared type variable: its bounds (empty when unbounded), or
 * "fixed" for the owner's parameters, which the receiver fixes.
 */
type Vars = Map<string, string[] | "fixed">;

/**
 * A callable's shape. The compiler's inputs, result and suspension flag
 * win over the ones read from the signature's text, which stays the source
 * of its type variables. A suspending callable writes `!` after its name
 * (`fn sleep!(…)`).
 */
function shape(candidate: Candidate): Shape | undefined {
  const sig = candidate.sig ?? "";
  const vars: Vars = new Map();
  const resolved =
    candidate.inputs && candidate.output !== undefined
      ? {
          inputs: candidate.inputs,
          output: candidate.output,
          suspending: candidate.suspending === true,
          vars,
        }
      : undefined;
  const self = candidate.self ?? "Self";
  const head = /\bfn(!?)\s+\w+(!?)/.exec(sig);
  if (!head) {
    return resolved;
  }
  const addVars = (list: string, fixed: boolean): void => {
    for (const part of splitTop(list)) {
      const decl = /^([A-Z]\w*)\s*(?:<\s*(.+))?$/.exec(part);
      if (decl) {
        const bounds = decl[2] ? splitTop(decl[2], "&") : [];
        vars.set(decl[1]!, fixed ? "fixed" : bounds);
      }
    }
  };
  const owner = /\[(.*)\]$/.exec(self);
  if (owner) {
    addVars(owner[1]!, true);
  }
  let at = head.index + head[0].length;
  if (sig[at] === "[") {
    const [generics, end] = group(sig, at);
    addVars(generics, false);
    at = end;
  }
  if (resolved) {
    return resolved;
  }
  if (sig[at] !== "(") {
    return undefined;
  }
  const [params, end] = group(sig, at);
  const inputs = splitTop(params).map((param) => {
    const receiver = /^(&(?:'\w+\s+)?(?:mut\s+)?)?self$/.exec(param);
    if (receiver) {
      return (receiver[1] ?? "") + self;
    }
    return param
      .replace(/^(?:mut\s+)?\w+\s*:\s*/, "")
      .replace(/\s*=.*$/, "")
      .trim();
  });
  const output =
    sig
      .slice(end)
      .trim()
      .replace(/^->\s*/, "")
      .replace(/:$/, "") || "void";
  return {
    inputs,
    output,
    vars,
    suspending: candidate.suspending ?? (head[1] === "!" || head[2] === "!"),
  };
}

function norm(type: string): string {
  return type
    .replace(/'\w+\s*/g, "")
    .replace(/\s+/g, "")
    .replace(/^std\.\w+\./, "");
}

/**
 * A type term. `head` is a name, a reference or pointer marker (`&`,
 * `&mut`, `*`, `*mut`), `?` for an option, `()` for a tuple or `fn` for a
 * callable shape (parameters, then the result). `args` is null for a bare
 * name written without brackets, which matches any arguments. A variable is
 * `{ v }`, named `q:T` for a query variable or `c:T` for a declared one.
 */
type Term = { head: string; args: Term[] | null } | { v: string };

/** Names the variables of one side: `q:` for the query, `c:` for the candidate. */
type Side = (name: string) => string | undefined;

function parseTerm(text: string, side: Side): Term {
  const parse = (part: string): Term => parseTerm(part, side);
  const ref = /^(?:&mut|&|\*mut|\*)/.exec(text);
  if (ref) {
    return { head: ref[0], args: [parse(text.slice(ref[0].length))] };
  }
  if (text.endsWith("?")) {
    return { head: "?", args: [parse(text.slice(0, -1))] };
  }
  const arrow = topArrow(text);
  if (arrow >= 0) {
    // `FnMut(A, B) -> R` and `fn(A) -> R`: the callable's name, then its
    // parameters and result.
    const callee = /^[\w.]*/.exec(text)![0];
    const params = text.slice(callee.length, arrow);
    const inner = params.startsWith("(") ? group(params, 0)[0] : params;
    return {
      head: callee || "fn",
      args: [...splitTop(inner).map(parse), parse(text.slice(arrow + 2))],
    };
  }
  if (text.startsWith("(")) {
    const [inner, end] = group(text, 0);
    if (end === text.length) {
      const parts = splitTop(inner);
      return parts.length === 1 ? parse(parts[0]!) : { head: "()", args: parts.map(parse) };
    }
  }
  const open = text.indexOf("[");
  if (open > 0) {
    return { head: text.slice(0, open), args: splitTop(group(text, open)[0]).map(parse) };
  }
  const name = side(text);
  return name ? { v: name } : { head: text, args: null };
}

const querySide: Side = (name) => (/^[A-Z]$/.test(name) ? `q:${name}` : undefined);

/**
 * One unification of a query pattern with a candidate's types: a single
 * substitution over both sides' variables, with an occurs check. A bounded
 * declared variable is known only by its bounds, so it unifies with a
 * pattern only through one of them.
 */
class Unifier {
  readonly #subst = new Map<string, Term>();
  readonly #vars: Vars;
  readonly side: Side;

  constructor(vars: Vars) {
    this.#vars = vars;
    this.side = (name) => (vars.has(name) ? `c:${name}` : undefined);
  }

  #walk(term: Term): Term {
    let at = term;
    while ("v" in at && this.#subst.has(at.v)) {
      at = this.#subst.get(at.v)!;
    }
    return at;
  }

  #occurs(name: string, term: Term): boolean {
    const at = this.#walk(term);
    if ("v" in at) {
      return at.v === name;
    }
    return (at.args ?? []).some((arg) => this.#occurs(name, arg));
  }

  #hasQueryVar(term: Term): boolean {
    const at = this.#walk(term);
    if ("v" in at) {
      return at.v.startsWith("q:");
    }
    return (at.args ?? []).some((arg) => this.#hasQueryVar(arg));
  }

  /**
   * Whether a declared variable may stand for `term`. The owner's
   * parameters are fixed by the receiver: only a query variable names them.
   * A bounded one is known only by its bounds. An unbounded one stands for
   * any concrete type, but does not absorb a structure the query spells out
   * with its own variables: `List[T]` against a bare `T` says nothing.
   */
  #declaredFits(decl: string[] | "fixed", term: Term): boolean {
    if (decl === "fixed") {
      return false;
    }
    if (decl.length) {
      return decl.some((bound) => this.unify(term, parseTerm(norm(bound), this.side)));
    }
    return !this.#hasQueryVar(term);
  }

  #bind(name: string, term: Term): boolean {
    if (this.#occurs(name, term)) {
      return false;
    }
    const decl = name.startsWith("c:") ? this.#vars.get(name.slice(2)) : undefined;
    if (decl !== undefined && !("v" in term) && !this.#declaredFits(decl, term)) {
      return false;
    }
    this.#subst.set(name, term);
    return true;
  }

  /** Unifies query term `pat` with candidate term `act`. */
  unify(pat: Term, act: Term): boolean {
    const left = this.#walk(pat);
    const right = this.#walk(act);
    if ("v" in left && "v" in right) {
      return left.v === right.v || this.#bind(left.v, right);
    }
    if ("v" in left) {
      return this.#bind(left.v, right);
    }
    if ("v" in right) {
      return this.#bind(right.v, left);
    }
    if (left.head !== right.head) {
      return false;
    }
    if (left.args === null || right.args === null) {
      // A bare name matches the outer type, whatever its arguments.
      return true;
    }
    const args = right.args;
    return (
      left.args.length === args.length && left.args.every((arg, i) => this.unify(arg, args[i]!))
    );
  }
}

const REF = /^(?:&mut|&|\*mut|\*)/;

/** An input pattern without a reference also matches through one. */
function inputTerms(pattern: string, actual: string, unifier: Unifier): [Term, Term] {
  const pat = norm(pattern);
  const act = norm(actual);
  return [
    parseTerm(pat, querySide),
    parseTerm(REF.test(pat) ? act : act.replace(REF, ""), unifier.side),
  ];
}

/** The implemented trait of an `impl[...] Trait for Type` header. */
function implTrait(header: string): string | undefined {
  let rest = header.replace(/^impl/, "");
  if (rest.startsWith("[")) {
    rest = rest.slice(group(rest, 0)[1]);
  }
  const found = /^\s*(.+?)\s+for\s+/.exec(rest);
  return found ? found[1]!.replace(/\s+/g, "") : undefined;
}

function matchesName(query: { text: string; suspending: boolean }, candidate: Candidate): boolean {
  const hit =
    candidate.qualified.toLowerCase().includes(query.text) ||
    candidate.name.toLowerCase().includes(query.text);
  return (
    hit && (!query.suspending || (candidate.suspending ?? shape(candidate)?.suspending === true))
  );
}

function matchesImpl(wanted: string, candidate: Candidate): boolean {
  if (candidate.trait && !wanted.includes("[")) {
    return candidate.trait === wanted || candidate.trait.endsWith("." + wanted);
  }
  const trait = candidate.impl ? implTrait(candidate.impl) : undefined;
  if (!trait) {
    return false;
  }
  return wanted.includes("[") ? trait === wanted : trait.split("[")[0] === wanted;
}

function matchesType(
  query: { suspending: boolean; input: string; output: string },
  candidate: Candidate,
): boolean {
  const sig = shape(candidate);
  if (!sig || (query.suspending && !sig.suspending)) {
    return false;
  }
  const fitsOutput = (unifier: Unifier): boolean =>
    !query.output ||
    unifier.unify(
      parseTerm(norm(query.output), querySide),
      parseTerm(norm(sig.output), unifier.side),
    );
  if (!query.input) {
    return fitsOutput(new Unifier(sig.vars));
  }
  return sig.inputs.some((actual) => {
    const unifier = new Unifier(sig.vars);
    const [pat, act] = inputTerms(query.input, actual, unifier);
    return unifier.unify(pat, act) && fitsOutput(unifier);
  });
}

export function matches(query: Query, candidate: Candidate): boolean {
  switch (query.kind) {
    case "empty":
      return true;
    case "name":
      return matchesName(query, candidate);
    case "impl":
      return matchesImpl(query.trait, candidate);
    case "type":
      return matchesType(query, candidate);
  }
}
