import type { Sym } from "./data.ts";

// One grammar for global search and the method filter (HD_DOC.md I3).
// Only query paths can be abbreviated. Once bound, a variable compares
// complete compiler identities even when both names end in the same word.
type Term = { head: string; args?: Term[]; pattern?: boolean } | { v: string };
type Params = Record<string, string | null>;

export type Query =
  | { kind: "empty" | "incomplete" }
  | { kind: "name"; spelling: string; text: string; suspending: boolean }
  | { kind: "impl"; trait: Term }
  | { kind: "type"; suspending: boolean; input?: Term; output?: Term };

export interface Candidate {
  name: string;
  qualified: string;
  trait?: string;
  params?: Params;
  suspending?: boolean;
  inputs?: string[];
  output?: string;
}

export function candidate(sym: Sym): Candidate {
  const name = sym.q.split(".").at(-1) ?? sym.q;
  return {
    name,
    qualified: sym.q,
    params: sym.g,
    trait: sym.trait,
    ...(sym.i ? { suspending: sym.x === 1 } : {}),
    ...(sym.i ? { inputs: sym.i } : {}),
    ...(sym.r ? { output: sym.r } : {}),
  };
}

// Only split at a top-level arrow. A callable in input position can be
// grouped, e.g. (fn(A) -> B) -> B.
function topArrow(text: string): number {
  let depth = 0;
  for (let i = 0; i < text.length - 1; i++) {
    const ch = text[i];
    if (ch === "(" || ch === "[") {
      depth++;
    } else if (ch === ")" || ch === "]") {
      depth--;
    } else if (!depth && ch === "-" && text[i + 1] === ">") {
      return i;
    }
  }
  return -1;
}

// A bounded descent over a single token stream. Stop at malformed or
// unusually deep input, including pasted runs of prefixes and suffixes.
function term(text: string, letters?: string[], params?: Params): Term | undefined {
  const tokens = text.replace(/'\w+\s*,?/g, "").match(/->|[\w.]+|\S/g) ?? [];
  let at = 0;
  const take = (token: string): boolean => {
    if (tokens[at] !== token) {
      return false;
    }
    at++;
    return true;
  };
  function list(close: string, depth: number): Term[] | undefined {
    const args: Term[] = [];
    if (take(close)) {
      return args;
    }
    do {
      const part = read(depth + 1);
      if (!part) {
        return;
      }
      args.push(part);
    } while (take(","));
    return take(close) ? args : undefined;
  }
  function named(depth: number): Term | undefined {
    const literal = take("`");
    const head = tokens[at++];
    if (!head || !/^\w+(?:\.\w+)*$/.test(head) || (literal && !take("`"))) {
      return;
    }
    const pattern = Boolean(letters);
    if (take("[")) {
      const args = list("]", depth);
      if (!args?.length) {
        return;
      }
      return { head, args, pattern };
    } else if (take("(")) {
      const args = list(")", depth);
      if (!args || !take("->")) {
        return;
      }
      const result = read(depth + 1);
      if (!result) {
        return;
      }
      return { head, args: [...args, result], pattern };
    }
    return bare(head, literal);
  }
  function bare(head: string, literal: boolean): Term {
    if (letters && !literal && /^[A-Z]$/.test(head) && !letters.includes(head)) {
      return { v: "q:" + head };
    } else if (params && Object.hasOwn(params, head)) {
      return { v: "c:" + head };
    } else {
      return { head, pattern: Boolean(letters) };
    }
  }
  function read(depth: number): Term | undefined {
    if (depth > 48) {
      return;
    }
    let value: Term;
    if (take("&") || take("*")) {
      const head = tokens[at - 1]! + (take("mut") ? "mut" : "");
      const inner = read(depth + 1);
      return inner && { head, args: [inner] };
    }
    if (take("(")) {
      const args = list(")", depth);
      if (!args) {
        return;
      }
      value = args.length === 1 ? args[0]! : { head: "()", args };
    } else {
      const path = named(depth);
      if (!path) {
        return;
      }
      value = path;
    }
    while (take("?")) {
      if (++depth > 48) {
        return;
      }
      value = { head: "?", args: [value] };
    }
    return value;
  }
  const result = read(0);
  return at === tokens.length ? result : undefined;
}

function signature(text: string, arrow: number, suspending: boolean, letters: string[]): Query {
  const incomplete = { kind: "incomplete" } as const;
  const before = text
    .slice(0, arrow)
    .trim()
    .replace(/^fn(?=\()/, "");
  const after = text.slice(arrow + 2).trim();
  const input = term(before, letters);
  const output = term(after, letters);
  if ((!before && !after) || (before && !input) || (after && !output)) {
    return incomplete;
  }
  return { kind: "type", suspending, input, output };
}

export function parseQuery(input: string, letters: string[] = []): Query {
  let text = input.trim();
  if (!text) {
    return { kind: "empty" };
  }
  const incomplete = { kind: "incomplete" } as const;
  if (/^impl(?:\s|$)/.test(text)) {
    const trait = term(text.slice(4), letters);
    return trait ? { kind: "impl", trait } : incomplete;
  }
  const suspending = text.startsWith("fn!");
  if (suspending) {
    text = text.slice(3).trim();
  }
  const arrow = topArrow(text);
  if (arrow >= 0) {
    return signature(text, arrow, suspending, letters);
  }
  if (!text) {
    return { kind: "type", suspending };
  }
  if (text.startsWith("`") && text.endsWith("`") && text.length > 2) {
    text = text.slice(1, -1);
  } else if (/[[\]()&`?>-]/.test(text)) {
    return incomplete;
  }
  return { kind: "name", spelling: text, text: text.toLowerCase(), suspending };
}

// A trial is scoped to one input and the result. Follow substitutions
// without expanding a shared subtree, and reject cycles such as T = T?.
class Unifier {
  readonly #subst = new Map<string, Term>();
  readonly #params: Params;
  constructor(params: Params) {
    this.#params = params;
  }
  #walk(node: Term): Term {
    while ("v" in node && this.#subst.has(node.v)) {
      node = this.#subst.get(node.v)!;
    }
    return node;
  }

  #bind(name: string, value: Term): boolean {
    const bound = name.startsWith("c:") ? this.#params[name.slice(2)] : undefined;
    const pending = [value];
    const seen = new Set<Term>();
    while (pending.length) {
      const node = this.#walk(pending.pop()!);
      if (seen.has(node)) {
        continue;
      }
      seen.add(node);
      if ("v" in node) {
        if (node.v === name || (bound === null && node.v.startsWith("q:"))) {
          return false;
        }
      } else {
        for (const arg of node.args ?? []) {
          pending.push(arg);
        }
      }
    }
    this.#subst.set(name, value);
    return true;
  }

  #assign(name: string, value: Term, pending: [Term, Term][]): boolean {
    if ("v" in value && value.v === name) {
      return true;
    }
    const bound = name.startsWith("c:") && this.#params[name.slice(2)];
    if (bound && !("v" in value)) {
      // A declared bound is searchable as written. Do not follow
      // chains of obligations, even for a recursive trait bound.
      const found = bound
        .split(/\s+&\s+/)
        .map((part) => term(part))
        .find((node) => node && "head" in node && sameHead(value, node));
      if (!found) {
        return false;
      }
      pending.push([value, found]);
    }
    return this.#bind(name, value);
  }
  fits(pattern: Term, actual: Term): boolean {
    const pending: [Term, Term][] = [[pattern, actual]];
    const seen = new Map<Term, Set<Term>>();
    while (pending.length) {
      const [first, second] = pending.pop()!;
      const left = this.#walk(first);
      const right = this.#walk(second);
      if ("v" in left) {
        if (!this.#assign(left.v, right, pending)) {
          return false;
        }
        continue;
      }
      if ("v" in right) {
        if (!this.#assign(right.v, left, pending)) {
          return false;
        }
        continue;
      }
      if (!sameHead(left, right)) {
        return false;
      }
      if (!left.args || !right.args) {
        continue;
      }
      if (left.args.length !== right.args.length) {
        return false;
      }
      const paired = seen.get(left) ?? new Set<Term>();
      if (paired.has(right)) {
        continue;
      }
      paired.add(right);
      seen.set(left, paired);
      for (let i = left.args.length - 1; i >= 0; i--) {
        pending.push([left.args[i]!, right.args[i]!]);
      }
    }
    return true;
  }
}

type Named = Extract<Term, { head: string }>;
function sameHead(left: Named, right: Named): boolean {
  return (
    left.head === right.head ||
    (Boolean(left.pattern) && right.head.endsWith("." + left.head)) ||
    (Boolean(right.pattern) && left.head.endsWith("." + right.head))
  );
}

export function matches(query: Query, candidate: Candidate): boolean {
  switch (query.kind) {
    case "empty":
      return true;
    case "incomplete":
      return false;
    case "name":
      return (
        (!query.suspending || candidate.suspending === true) &&
        (candidate.qualified.toLowerCase().includes(query.text) ||
          candidate.name.toLowerCase().includes(query.text))
      );
    case "impl": {
      const trait = candidate.trait && term(candidate.trait);
      return trait ? new Unifier({}).fits(query.trait, trait) : false;
    }
    case "type": {
      return matchesType(query, candidate);
    }
  }
}
function matchesType(query: Extract<Query, { kind: "type" }>, candidate: Candidate): boolean {
  if (!candidate.inputs || !candidate.output || (query.suspending && !candidate.suspending)) {
    return false;
  }
  const params = candidate.params ?? {};
  const output = query.output && term(candidate.output, undefined, params);
  const result = (trial: Unifier): boolean =>
    !query.output || (output !== undefined && trial.fits(query.output, output));
  const input = query.input;
  if (!input) {
    return result(new Unifier(params));
  }
  return candidate.inputs.some((text) => {
    let actual = term(text, undefined, params);
    if (!actual) {
      return false;
    }
    const ref = (node: Term): boolean => "head" in node && /^[&*]/.test(node.head);
    if (!ref(input) && ref(actual) && "args" in actual) {
      actual = actual.args![0]!;
    }
    const trial = new Unifier(params);
    return trial.fits(input, actual) && result(trial);
  });
}
