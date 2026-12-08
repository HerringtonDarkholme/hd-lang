//! Regular expressions in the RE2 subset: a port of hd's std.regex
//! (lib/std/regex.hd), the engine main.hd searches with.
//!
//! `Regex::new` parses a pattern into a tree and compiles the tree into a
//! program for a Pike VM. A prefilter taken from the tree (a literal every
//! match holds, and the bytes a match can start with) lets a search start
//! only where a match could start and jump over the text between. A search
//! for a match's bounds runs a lazy DFA forward for its end and another in
//! reverse for its start; a search that wants groups runs a bounded
//! backtracker on a short text, or over the bounds the DFAs found, and the
//! Pike VM when the backtracker's visited set would be too large or a DFA's
//! cache gives out. Every search takes time linear in the program size
//! times the text length.
//!
//! Ported as hd's engine works, with these differences: the parser rejects
//! case-insensitive matching (`(?i)`) and Unicode classes (`\p`), which need
//! hd's Unicode tables; a capture search the backtracker cannot hold goes
//! to the Pike VM, without hd's one-pass search before it; and the literal
//! search compares 16 starts at a time with plain array code that LLVM
//! vectorizes, where hd uses its SIMD type.

// The repo bans std's slice sorts for the browser compiler's download size;
// a bench program has no such budget, and hd_base is not a std crate.
#![allow(clippy::disallowed_methods)]

use std::cell::{Cell, RefCell};
use std::fmt;

// ---- Errors ----------------------------------------------------------------

/// Why a pattern failed to compile; each carries its byte position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegexError {
    MissingParen(usize),
    UnmatchedParen(usize),
    MissingBracket(usize),
    BadEscape(usize),
    BadRange(usize),
    NothingToRepeat(usize),
    BadRepeat(usize),
    UnsupportedGroup(usize),
    BadGroupName(usize),
    DuplicateGroupName(usize),
    TooLarge(usize),
    /// Syntax hd supports that this port does not: `(?i)` and `\p`.
    Unsupported(usize),
}

impl fmt::Display for RegexError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RegexError::MissingParen(at) => write!(f, "missing closing ) at byte {at}"),
            RegexError::UnmatchedParen(at) => write!(f, "unexpected ) at byte {at}"),
            RegexError::MissingBracket(at) => write!(f, "missing closing ] at byte {at}"),
            RegexError::BadEscape(at) => write!(f, "invalid escape at byte {at}"),
            RegexError::BadRange(at) => write!(f, "invalid character class range at byte {at}"),
            RegexError::NothingToRepeat(at) => {
                write!(f, "missing argument to repetition operator at byte {at}")
            }
            RegexError::BadRepeat(at) => write!(f, "invalid repeat count at byte {at}"),
            RegexError::UnsupportedGroup(at) => write!(f, "unsupported group at byte {at}"),
            RegexError::BadGroupName(at) => write!(f, "invalid named capture at byte {at}"),
            RegexError::DuplicateGroupName(at) => {
                write!(f, "duplicate capture group name at byte {at}")
            }
            RegexError::TooLarge(at) => write!(f, "expression too large at byte {at}"),
            RegexError::Unsupported(at) => {
                write!(
                    f,
                    "case folding and Unicode classes are not ported, at byte {at}"
                )
            }
        }
    }
}

/// The most instructions a compiled pattern may have.
const MAX_PROGRAM: usize = 10000;
/// The most a counted repetition may count.
const MAX_REPEAT: usize = 1000;
/// The most visited bits the backtracker keeps, 32 KiB, as Go's
/// regexp/backtrack.go (maxBacktrackVector); a longer span goes to the
/// Pike VM.
const MAX_VISITED: usize = 262144;
/// The visited words a backtracking search zeroes before it starts.
const FIRST_VISITED: usize = 32;

// Inline flags.
const FLAG_FOLD: u32 = 1;
const FLAG_DOT_NL: u32 = 2;
const FLAG_MULTI_LINE: u32 = 4;
const FLAG_UNGREEDY: u32 = 8;

const MAX_SCALAR: i32 = 0x10ffff;

// ---- Syntax tree -----------------------------------------------------------

/// A pattern split into its characters, with the byte offset of each and the
/// pattern's length last.
struct Pattern<'p> {
    text: &'p str,
    chars: Vec<char>,
    offsets: Vec<usize>,
}

impl<'p> Pattern<'p> {
    fn of(text: &'p str) -> Self {
        let mut chars = Vec::new();
        let mut offsets = Vec::new();
        for (offset, c) in text.char_indices() {
            chars.push(c);
            offsets.push(offset);
        }
        offsets.push(text.len());
        Pattern {
            text,
            chars,
            offsets,
        }
    }

    fn piece(&self, start: usize, end: usize) -> &'p str {
        &self.text[self.offsets[start]..self.offsets[end]]
    }

    fn at(&self, index: usize) -> Option<char> {
        self.chars.get(index).copied()
    }

    fn has(&self, index: usize, c: char) -> bool {
        self.at(index) == Some(c)
    }

    fn offset(&self, index: usize) -> usize {
        self.offsets[index]
    }
}

#[derive(Clone)]
enum Node {
    Empty,
    Literal(char),
    AnyChar,
    Class(Vec<ClassItem>, bool),
    Begin,
    End,
    Assert(i32),
    Group(Box<Node>, usize),
    Concat(Vec<Node>),
    Alternate(Vec<Node>),
    Repeat(Box<Node>, usize, Option<usize>, bool),
}

/// One member of a bracketed class, or a whole `\d`, `\w`, or `\s` class.
#[derive(Clone)]
enum ClassItem {
    Range(char, char),
    Digit(bool),
    Word(bool),
    Space(bool),
    Scalars(Vec<i32>, bool),
}

/// A parsed piece and the index of the character after it.
struct Step {
    node: Node,
    next: usize,
    flags_only: bool,
}

impl Step {
    fn of(node: Node, next: usize) -> Self {
        Step {
            node,
            next,
            flags_only: false,
        }
    }
}

/// `a|b|c`: one or more concatenations.
fn parse_alternation(
    source: &Pattern,
    start: usize,
    names: &mut Vec<String>,
    flags: &mut u32,
) -> Result<Step, RegexError> {
    let mut branches = Vec::new();
    let mut at = start;
    loop {
        let branch = parse_concat(source, at, names, flags)?;
        branches.push(branch.node);
        at = branch.next;
        if source.has(at, '|') {
            at += 1;
        } else {
            break;
        }
    }
    if branches.len() == 1 {
        return Ok(Step::of(branches.pop().expect("one branch"), at));
    }
    Ok(Step::of(Node::Alternate(branches), at))
}

/// A run of atoms, each with at most one quantifier, up to `|`, `)`, or the
/// end.
fn parse_concat(
    source: &Pattern,
    start: usize,
    names: &mut Vec<String>,
    flags: &mut u32,
) -> Result<Step, RegexError> {
    let mut items = Vec::new();
    let mut pending: Option<Node> = None;
    let mut quantified = false;
    let mut at = start;
    while at < source.chars.len() {
        let c = source.chars[at];
        if c == '|' || c == ')' {
            break;
        }
        if quantifier_at(source, at) {
            let node = match pending.take() {
                Some(node) if !quantified => node,
                _ => return Err(RegexError::NothingToRepeat(source.offset(at))),
            };
            let repeated = parse_repeat(source, Step::of(node, at), *flags)?;
            pending = Some(repeated.node);
            quantified = true;
            at = repeated.next;
            continue;
        }
        let atom = parse_atom(source, at, names, flags)?;
        at = atom.next;
        if atom.flags_only {
            // Go's parser keeps its previous item across a flag setting.
            quantified = false;
            continue;
        }
        if let Some(node) = pending.take() {
            items.push(node);
        }
        pending = Some(atom.node);
        quantified = false;
    }
    if let Some(node) = pending {
        items.push(node);
    }
    Ok(match items.len() {
        0 => Step::of(Node::Empty, at),
        1 => Step::of(items.pop().expect("one item"), at),
        _ => Step::of(Node::Concat(items), at),
    })
}

fn quantifier_at(source: &Pattern, at: usize) -> bool {
    match source.at(at) {
        Some('*' | '+' | '?') => true,
        Some('{') => counts_at(source, at).is_some(),
        _ => false,
    }
}

/// The counts of a well-formed `{m}`, `{m,}`, or `{m,n}`. Any other `{` is a
/// literal.
struct Counts {
    min: usize,
    max: Option<usize>,
    next: usize,
}

fn counts_at(source: &Pattern, start: usize) -> Option<Counts> {
    if !source.has(start, '{') {
        return None;
    }
    let (low, low_next) = number_at(source, start + 1);
    if low_next == start + 1 {
        return None;
    }
    match source.at(low_next) {
        Some('}') => Some(Counts {
            min: low,
            max: Some(low),
            next: low_next + 1,
        }),
        Some(',') => {
            let (high, high_next) = number_at(source, low_next + 1);
            if !source.has(high_next, '}') {
                return None;
            }
            Some(Counts {
                min: low,
                max: if high_next == low_next + 1 {
                    None
                } else {
                    Some(high)
                },
                next: high_next + 1,
            })
        }
        _ => None,
    }
}

/// A run of ASCII digits, held below 100000 so it cannot overflow.
fn number_at(source: &Pattern, start: usize) -> (usize, usize) {
    let mut value = 0;
    let mut at = start;
    while let Some(c @ '0'..='9') = source.at(at) {
        if value < 100000 {
            value = value * 10 + (c as usize - '0' as usize);
        }
        at += 1;
    }
    (value, at)
}

/// A quantifier after `atom`, if one follows, with its lazy `?`.
fn parse_repeat(source: &Pattern, atom: Step, flags: u32) -> Result<Step, RegexError> {
    let at = atom.next;
    let mut min = 0;
    let mut max = None;
    let mut next = at + 1;
    match source.at(at) {
        Some('*') => {}
        Some('+') => min = 1,
        Some('?') => max = Some(1),
        Some('{') => {
            let Some(counts) = counts_at(source, at) else {
                return Ok(atom);
            };
            min = counts.min;
            max = counts.max;
            next = counts.next;
            let bad = min > MAX_REPEAT || max.is_some_and(|high| high > MAX_REPEAT || high < min);
            if bad {
                return Err(RegexError::BadRepeat(source.offset(at)));
            }
        }
        _ => return Ok(atom),
    }
    let mut greedy = flags & FLAG_UNGREEDY == 0;
    if source.has(next, '?') {
        greedy = !greedy;
        next += 1;
    }
    Ok(Step::of(
        Node::Repeat(Box::new(atom.node), min, max, greedy),
        next,
    ))
}

fn parse_atom(
    source: &Pattern,
    at: usize,
    names: &mut Vec<String>,
    flags: &mut u32,
) -> Result<Step, RegexError> {
    let c = source.chars[at];
    match c {
        '(' => parse_group(source, at, names, flags),
        '[' => parse_class(source, at),
        '.' => Ok(Step::of(
            if *flags & FLAG_DOT_NL != 0 {
                Node::Class(vec![ClassItem::Scalars(vec![0, MAX_SCALAR], false)], false)
            } else {
                Node::AnyChar
            },
            at + 1,
        )),
        '^' => Ok(Step::of(
            if *flags & FLAG_MULTI_LINE != 0 {
                Node::Assert(0)
            } else {
                Node::Begin
            },
            at + 1,
        )),
        '$' => Ok(Step::of(
            if *flags & FLAG_MULTI_LINE != 0 {
                Node::Assert(1)
            } else {
                Node::End
            },
            at + 1,
        )),
        '\\' => {
            match source.at(at + 1) {
                Some('A') => return Ok(Step::of(Node::Begin, at + 2)),
                Some('z') => return Ok(Step::of(Node::End, at + 2)),
                Some('b') => return Ok(Step::of(Node::Assert(2), at + 2)),
                Some('B') => return Ok(Step::of(Node::Assert(3), at + 2)),
                _ => {}
            }
            let escaped = parse_escape(source, at)?;
            let node = match escaped.item {
                Some(item) => Node::Class(vec![item], false),
                None => Node::Literal(escaped.value),
            };
            Ok(Step::of(node, escaped.next))
        }
        _ => Ok(Step::of(Node::Literal(c), at + 1)),
    }
}

/// Capturing, noncapturing, named and inline-flag groups. A capture group
/// takes the next number when its `(` is read.
fn parse_group(
    source: &Pattern,
    open: usize,
    names: &mut Vec<String>,
    flags: &mut u32,
) -> Result<Step, RegexError> {
    let saved = *flags;
    let mut start = open + 1;
    let mut capturing = true;
    let mut name = String::new();
    if source.has(start, '?') {
        let mut name_start = None;
        if source.has(start + 1, ':') {
            capturing = false;
            start += 2;
        } else if source.has(start + 1, 'P') && source.has(start + 2, '<') {
            name_start = Some(start + 3);
        } else if source.has(start + 1, '<')
            && !source.has(start + 2, '=')
            && !source.has(start + 2, '!')
        {
            name_start = Some(start + 2);
        } else {
            let (parsed, next, scoped) = inline_flags(source, start + 1, *flags, open)?;
            *flags = parsed;
            if !scoped {
                return Ok(Step {
                    node: Node::Empty,
                    next,
                    flags_only: true,
                });
            }
            capturing = false;
            start = next;
        }
        if let Some(name_at) = name_start {
            let mut close = name_at;
            while close < source.chars.len() && !source.has(close, '>') {
                close += 1;
            }
            if close >= source.chars.len() || !group_name(source, name_at, close) {
                return Err(RegexError::BadGroupName(source.offset(open)));
            }
            name = source.piece(name_at, close).to_owned();
            if names.contains(&name) {
                return Err(RegexError::DuplicateGroupName(source.offset(open)));
            }
            start = close + 1;
        }
    }
    let index = names.len();
    if capturing {
        names.push(name);
    }
    let inner = parse_alternation(source, start, names, flags)?;
    *flags = saved;
    if !source.has(inner.next, ')') {
        return Err(RegexError::MissingParen(source.offset(open)));
    }
    let node = if capturing {
        Node::Group(Box::new(inner.node), index)
    } else {
        inner.node
    };
    Ok(Step::of(node, inner.next + 1))
}

/// Go regexp/syntax's inline-flag scope: set before '-', clear after it.
/// Returns the flags, the index after the flags, and whether a `:` opens a
/// group they scope.
fn inline_flags(
    source: &Pattern,
    start: usize,
    initial: u32,
    open: usize,
) -> Result<(u32, usize, bool), RegexError> {
    let mut flags = initial;
    let mut clear = false;
    let mut any = false;
    let mut at = start;
    while at < source.chars.len() {
        let c = source.chars[at];
        if c == ':' || c == ')' {
            if !any {
                break;
            }
            return Ok((flags, at + 1, c == ':'));
        }
        if c == '-' {
            if clear {
                break;
            }
            clear = true;
            any = false;
        } else {
            let bit = match c {
                'i' => return Err(RegexError::Unsupported(source.offset(at))),
                's' => FLAG_DOT_NL,
                'm' => FLAG_MULTI_LINE,
                'U' => FLAG_UNGREEDY,
                _ => return Err(RegexError::UnsupportedGroup(source.offset(open))),
            };
            flags = if clear { flags & !bit } else { flags | bit };
            any = true;
        }
        at += 1;
    }
    debug_assert!(initial & FLAG_FOLD == 0);
    Err(RegexError::UnsupportedGroup(source.offset(open)))
}

/// Whether characters `start` to `end` form a group name: an ASCII letter or
/// `_`, then ASCII letters, digits, and `_`.
fn group_name(source: &Pattern, start: usize, end: usize) -> bool {
    end > start
        && !source.chars[start].is_ascii_digit()
        && source.chars[start..end].iter().all(|&c| word_char(c))
}

/// An escape: a Perl class item, or one character.
struct Escape {
    item: Option<ClassItem>,
    value: char,
    next: usize,
}

fn parse_escape(source: &Pattern, at: usize) -> Result<Escape, RegexError> {
    let bad = || RegexError::BadEscape(source.offset(at));
    let e = source.at(at + 1).ok_or_else(bad)?;
    let next = at + 2;
    let class = |item| {
        Ok(Escape {
            item: Some(item),
            value: e,
            next,
        })
    };
    match e {
        'd' | 'D' => return class(ClassItem::Digit(e == 'D')),
        'w' | 'W' => return class(ClassItem::Word(e == 'W')),
        's' | 'S' => return class(ClassItem::Space(e == 'S')),
        'p' | 'P' => return Err(RegexError::Unsupported(source.offset(at))),
        'x' => {
            let (start, end) = if source.has(next, '{') {
                let mut end = next + 1;
                while end < source.chars.len() && !source.has(end, '}') {
                    end += 1;
                }
                if !source.has(end, '}') {
                    return Err(bad());
                }
                (next + 1, end)
            } else {
                (next, next + 2)
            };
            if end > source.chars.len() || end == start {
                return Err(bad());
            }
            let mut point: u32 = 0;
            for &c in &source.chars[start..end] {
                let digit = c.to_digit(16).ok_or_else(bad)?;
                // The next hex digit must stay within the scalar maximum.
                if point > MAX_SCALAR as u32 / 16 {
                    return Err(bad());
                }
                point = point * 16 + digit;
            }
            let value = char::from_u32(point).ok_or_else(bad)?;
            let next = if source.has(next, '{') { end + 1 } else { end };
            return Ok(Escape {
                item: None,
                value,
                next,
            });
        }
        _ => {}
    }
    let value = match e {
        'n' => '\n',
        't' => '\t',
        'r' => '\r',
        'f' => '\u{c}',
        'v' => '\u{b}',
        'a' => '\u{7}',
        _ if e.is_ascii_punctuation() => e,
        _ => return Err(bad()),
    };
    Ok(Escape {
        item: None,
        value,
        next,
    })
}

/// `[...]` and `[^...]`. A `]` first is a literal.
fn parse_class(source: &Pattern, open: usize) -> Result<Step, RegexError> {
    let mut at = open + 1;
    let mut negated = false;
    if source.has(at, '^') {
        negated = true;
        at += 1;
    }
    let mut items = Vec::new();
    let mut first = true;
    loop {
        match source.at(at) {
            None => return Err(RegexError::MissingBracket(source.offset(open))),
            Some(']') if !first => break,
            Some(_) => {}
        }
        first = false;
        let (low_item, low, low_next) = class_char(source, at)?;
        let range_follows = source.has(low_next, '-')
            && source.at(low_next + 1).is_some()
            && !source.has(low_next + 1, ']');
        match low_item {
            Some(item) => {
                if range_follows {
                    return Err(RegexError::BadRange(source.offset(at)));
                }
                items.push(item);
                at = low_next;
            }
            None if range_follows => {
                let (high_item, high, high_next) = class_char(source, low_next + 1)?;
                if high_item.is_some() || high < low {
                    return Err(RegexError::BadRange(source.offset(at)));
                }
                items.push(ClassItem::Range(low, high));
                at = high_next;
            }
            None => {
                items.push(ClassItem::Range(low, low));
                at = low_next;
            }
        }
    }
    Ok(Step::of(Node::Class(items, negated), at + 1))
}

fn class_char(source: &Pattern, at: usize) -> Result<(Option<ClassItem>, char, usize), RegexError> {
    let c = source.chars[at];
    if c == '\\' {
        let escaped = parse_escape(source, at)?;
        return Ok((escaped.item, escaped.value, escaped.next));
    }
    Ok((None, c, at + 1))
}

fn word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The ranges of scalar values a class's items match. `\d` and `\w` are
/// ASCII; `\s` is RE2/Go ASCII whitespace.
fn class_ranges(items: &[ClassItem]) -> Vec<i32> {
    let mut ranges = Vec::new();
    for item in items {
        match item {
            ClassItem::Range(low, high) => {
                ranges.push(*low as i32);
                ranges.push(*high as i32);
            }
            ClassItem::Scalars(bounds, negated) => push_ranges(&mut ranges, bounds, *negated),
            ClassItem::Digit(negated) => push_ranges(&mut ranges, &[48, 57], *negated),
            ClassItem::Word(negated) => {
                push_ranges(&mut ranges, &[48, 57, 65, 90, 95, 95, 97, 122], *negated)
            }
            ClassItem::Space(negated) => {
                push_ranges(&mut ranges, &[9, 10, 12, 13, 32, 32], *negated)
            }
        }
    }
    ranges
}

/// Pushes the sorted ranges `set`, or, when `negated`, the ranges between
/// them up to the largest scalar value.
fn push_ranges(ranges: &mut Vec<i32>, set: &[i32], negated: bool) {
    if !negated {
        ranges.extend_from_slice(set);
        return;
    }
    let mut low = 0;
    for pair in set.as_chunks::<2>().0 {
        if pair[0] > low {
            ranges.push(low);
            ranges.push(pair[0] - 1);
        }
        low = pair[1] + 1;
    }
    if low <= MAX_SCALAR {
        ranges.push(low);
        ranges.push(MAX_SCALAR);
    }
}

// ---- Program ---------------------------------------------------------------

/// The VM's instructions, as `compile` writes them. `Split` tries its first
/// target before its second.
#[derive(Clone)]
enum Inst {
    Char(i32),
    AnyChar,
    Class(Vec<i32>, bool),
    Begin,
    End,
    Assert(i32),
    Split(usize, usize),
    Jump(usize),
    Save(usize),
    Done,
}

/// How many instructions `compile` emits for `node`, held at
/// MAX_PROGRAM + 1 so it cannot overflow.
fn program_size(node: &Node) -> usize {
    let capped = |size: usize| size.min(MAX_PROGRAM + 1);
    let scaled = |size: usize, count: usize| {
        if count == 0 {
            0
        } else if size > MAX_PROGRAM / count {
            MAX_PROGRAM + 1
        } else {
            size * count
        }
    };
    match node {
        Node::Empty => 0,
        Node::Group(body, _) => program_size(body),
        Node::Concat(items) => items
            .iter()
            .fold(0, |total, item| capped(total + program_size(item))),
        Node::Alternate(branches) => {
            branches
                .iter()
                .fold(0, |total, branch| capped(total + program_size(branch) + 2))
                - 2
        }
        Node::Repeat(body, min, max, _) => {
            let size = program_size(body);
            match max {
                None if *min == 0 => capped(size + 2),
                None => capped(scaled(size, *min) + 1),
                Some(high) => capped(scaled(size, *min) + scaled(size + 1, high - min)),
            }
        }
        _ => 1,
    }
}

/// A split that prefers `body` when greedy and `out` when lazy.
fn choice(body: usize, out: usize, greedy: bool) -> Inst {
    if greedy {
        Inst::Split(body, out)
    } else {
        Inst::Split(out, body)
    }
}

fn compile(node: &Node, program: &mut Vec<Inst>) {
    match node {
        Node::Empty => {}
        Node::Literal(value) => program.push(Inst::Char(*value as i32)),
        Node::AnyChar => program.push(Inst::AnyChar),
        Node::Class(items, negated) => program.push(Inst::Class(class_ranges(items), *negated)),
        Node::Begin => program.push(Inst::Begin),
        Node::End => program.push(Inst::End),
        Node::Assert(kind) => program.push(Inst::Assert(*kind)),
        Node::Group(body, index) => {
            program.push(Inst::Save(2 * index));
            compile(body, program);
            program.push(Inst::Save(2 * index + 1));
        }
        Node::Concat(items) => {
            for item in items {
                compile(item, program);
            }
        }
        Node::Alternate(branches) => {
            // split L1, next; L1: a; jump end; next: split L2, ...; last
            let mut jumps = Vec::new();
            for (index, branch) in branches.iter().enumerate() {
                if index + 1 < branches.len() {
                    let split = program.len();
                    program.push(Inst::Split(split + 1, 0));
                    compile(branch, program);
                    jumps.push(program.len());
                    program.push(Inst::Jump(0));
                    program[split] = Inst::Split(split + 1, program.len());
                } else {
                    compile(branch, program);
                }
            }
            for jump in jumps {
                program[jump] = Inst::Jump(program.len());
            }
        }
        Node::Repeat(body, min, max, greedy) => match max {
            None if *min == 0 => {
                // loop: split body, out; body; jump loop
                let loop_start = program.len();
                program.push(Inst::Split(0, 0));
                compile(body, program);
                program.push(Inst::Jump(loop_start));
                program[loop_start] = choice(loop_start + 1, program.len(), *greedy);
            }
            None => {
                for _ in 0..min - 1 {
                    compile(body, program);
                }
                // last: body; split last, out
                let last = program.len();
                compile(body, program);
                program.push(choice(last, program.len() + 1, *greedy));
            }
            Some(high) => {
                for _ in 0..*min {
                    compile(body, program);
                }
                // each optional copy: split body, out
                let mut splits = Vec::new();
                for _ in *min..*high {
                    splits.push(program.len());
                    program.push(Inst::Split(0, 0));
                    compile(body, program);
                }
                for split in splits {
                    program[split] = choice(split + 1, program.len(), *greedy);
                }
            }
        },
    }
}

// Instruction kinds, `Program::ops`. Ops CHAR to DONE are the ones a thread
// waits at for the next character.
const CHAR: u8 = 0;
const ANY: u8 = 1;
const CLASS: u8 = 2;
const NOT_CLASS: u8 = 3;
const DONE: u8 = 4;
const SPLIT: u8 = 5;
const JUMP: u8 = 6;
const SAVE: u8 = 7;
const BEGIN: u8 = 8;
const END: u8 = 9;
const ASSERT: u8 = 10;

/// The instructions as parallel arrays that the VM reads by index, so a step
/// compares integers instead of matching a variant.
///
/// | op | `left[pc]` | `right[pc]` |
/// | -- | ---------- | ----------- |
/// | CHAR, scalar in `points[pc]` | - | - |
/// | CLASS, NOT_CLASS | start of its ranges | end of them |
/// | SPLIT | first | second |
/// | JUMP | target | - |
/// | SAVE | slot | - |
/// | ASSERT, kind in `points[pc]` | - | - |
struct Program {
    ops: Vec<u8>,
    left: Vec<usize>,
    right: Vec<usize>,
    points: Vec<i32>,
    ranges: Vec<i32>,
    /// Two words per instruction: bit c of word 2 * pc + c / 64 is set when
    /// instruction pc, one of ops CHAR to NOT_CLASS, steps on ASCII scalar c.
    ascii: Vec<u64>,
    /// Two words per instruction, as `ascii`: the ASCII bytes a thread at
    /// the instruction can step on next, through the jumps, splits and
    /// saves it reaches; every bit when it may reach `Done` or an assertion
    /// first (`lookahead`).
    look: Vec<u64>,
    contextual: bool,
    /// Whether every match starts at byte 0.
    anchored: bool,
    /// The backtracker's visited bit of each instruction, or -1 for none:
    /// only an instruction that two or more edges lead into has one
    /// (selective memoization, Davis, Servant and Lee, IEEE S&P 2021).
    marks: Vec<i64>,
    marked: usize,
    /// Where a step from each instruction goes: the next one, past the jumps
    /// with no visited bit.
    steps: Vec<usize>,
    /// The offsets of the prefilter literal's packed pair (`rare_pair`).
    rare1: usize,
    rare2: usize,
}

/// The bits of word `word` of an ASCII bitmap that the range from `low` to
/// `high` covers.
fn ascii_mask(low: i32, high: i32, word: i32) -> u64 {
    let from = (low - 64 * word).max(0);
    let to = (high - 64 * word).min(63);
    if from > to {
        0
    } else {
        (!0u64 >> (63 - (to - from))) << from
    }
}

fn lower(program: Vec<Inst>) -> Program {
    let count = program.len();
    let mut ops = Vec::with_capacity(count);
    let mut left = Vec::with_capacity(count);
    let mut right = Vec::with_capacity(count);
    let mut points = Vec::with_capacity(count);
    let mut ranges = Vec::new();
    let mut contextual = false;
    for inst in program {
        let (op, first, second, point) = match inst {
            Inst::Char(value) => (CHAR, 0, 0, value),
            Inst::AnyChar => (ANY, 0, 0, 0),
            Inst::Class(bounds, negated) => {
                let first = ranges.len();
                ranges.extend_from_slice(&bounds);
                (
                    if negated { NOT_CLASS } else { CLASS },
                    first,
                    ranges.len(),
                    0,
                )
            }
            Inst::Done => (DONE, 0, 0, 0),
            Inst::Split(a, b) => (SPLIT, a, b, 0),
            Inst::Jump(target) => (JUMP, target, 0, 0),
            Inst::Save(slot) => (SAVE, slot, 0, 0),
            Inst::Begin => (BEGIN, 0, 0, 0),
            Inst::End => (END, 0, 0, 0),
            Inst::Assert(kind) => {
                contextual = true;
                (ASSERT, 0, 0, kind)
            }
        };
        ops.push(op);
        left.push(first);
        right.push(second);
        points.push(point);
    }
    let mut ascii = Vec::with_capacity(2 * count);
    for pc in 0..count {
        let op = ops[pc];
        for word in 0..2 {
            let mut bits = 0;
            if op == CHAR {
                bits = ascii_mask(points[pc], points[pc], word);
            } else if op == ANY {
                // Everything but the newline.
                bits = ascii_mask(0, 9, word) | ascii_mask(11, 127, word);
            } else if op <= NOT_CLASS {
                for pair in ranges[left[pc]..right[pc]].as_chunks::<2>().0 {
                    bits |= ascii_mask(pair[0], pair[1], word);
                }
                if op == NOT_CLASS {
                    bits = !bits;
                }
            }
            ascii.push(bits);
        }
    }
    let mut lowered = Program {
        ops,
        left,
        right,
        points,
        ranges,
        ascii,
        look: Vec::new(),
        contextual,
        anchored: false,
        marks: Vec::with_capacity(count),
        marked: 0,
        steps: Vec::with_capacity(count),
        rare1: 0,
        rare2: 0,
    };
    lowered.anchored = !restarts(&lowered);
    lowered.look = lookahead(&lowered);
    let mut into = vec![0usize; count];
    into[0] = 1;
    for pc in 0..count {
        let op = lowered.ops[pc];
        if op == SPLIT || op == JUMP {
            into[lowered.left[pc]] += 1;
        }
        if op == SPLIT {
            into[lowered.right[pc]] += 1;
        } else if op != DONE && op != JUMP {
            into[pc + 1] += 1;
        }
    }
    let mut marked = 0;
    for &ways in &into {
        lowered
            .marks
            .push(if ways > 1 { marked as i64 } else { -1 });
        if ways > 1 {
            marked += 1;
        }
    }
    lowered.marked = marked.max(1);
    for pc in 0..count {
        let mut target = pc + 1;
        while target < count && lowered.ops[target] == JUMP && lowered.marks[target] < 0 {
            target = lowered.left[target];
        }
        lowered.steps.push(target);
    }
    lowered
}

/// Each instruction's lookahead set (`Program::look`), by one depth-first
/// walk of the jumps, splits and saves, each instruction finished once. An
/// instruction met again before it is finished sits on a loop that reads
/// nothing, and takes every byte.
fn lookahead(program: &Program) -> Vec<u64> {
    let ops = &program.ops;
    let width = ops.len();
    let mut look = vec![0u64; 2 * width];
    let mut state = vec![0u8; width];
    let mut stack = Vec::new();
    for root in 0..width {
        if state[root] != 0 {
            continue;
        }
        stack.push(root);
        while let Some(&pc) = stack.last() {
            let op = ops[pc];
            if state[pc] == 2 {
                stack.pop();
                continue;
            }
            let first = if op == SAVE { pc + 1 } else { program.left[pc] };
            let second = if op == SPLIT {
                program.right[pc]
            } else {
                first
            };
            let epsilon = op > DONE && op < BEGIN;
            if epsilon && state[pc] == 0 {
                // Its branches first; it is finished when it comes back up.
                state[pc] = 1;
                if state[first] == 0 {
                    stack.push(first);
                }
                if state[second] == 0 {
                    stack.push(second);
                }
                continue;
            }
            for word in 0..2 {
                let bits = if op <= NOT_CLASS {
                    program.ascii[2 * pc + word]
                } else if epsilon {
                    // A branch still unfinished is on a loop that reads
                    // nothing: its set is not known, so every byte.
                    let a = if state[first] == 2 {
                        look[2 * first + word]
                    } else {
                        !0
                    };
                    let b = if state[second] == 2 {
                        look[2 * second + word]
                    } else {
                        !0
                    };
                    a | b
                } else {
                    !0
                };
                look[2 * pc + word] = bits;
            }
            state[pc] = 2;
            stack.pop();
        }
    }
    look
}

/// Whether a thread at instruction `pc` can step on `byte`, the next byte,
/// or 256 at the text's end, by its lookahead set: any byte past ASCII may,
/// and at the end only a full set.
#[inline(always)]
fn may_step(program: &Program, pc: usize, byte: usize) -> bool {
    if byte < 128 {
        return (program.look[2 * pc + (byte >> 6)] >> (byte & 63)) & 1 != 0;
    }
    byte < 256 || (program.look[2 * pc] == !0 && program.look[2 * pc + 1] == !0)
}

/// Whether a match can start past byte 0: whether instruction 0 reaches,
/// without passing a `^`, one that reads a character, ends the match, or
/// waits for the end.
fn restarts(program: &Program) -> bool {
    let ops = &program.ops;
    let mut seen = vec![false; ops.len()];
    let mut stack = vec![0];
    while let Some(pc) = stack.pop() {
        if seen[pc] {
            continue;
        }
        seen[pc] = true;
        let op = ops[pc];
        if op <= DONE || op == END {
            return true;
        }
        if op == SPLIT {
            stack.push(program.right[pc]);
        }
        if op == SPLIT || op == JUMP {
            stack.push(program.left[pc]);
        } else if op == SAVE || op == ASSERT {
            stack.push(pc + 1);
        }
    }
    false
}

/// Whether instruction `pc`, one of ops CHAR to NOT_CLASS, steps on scalar
/// `point`.
fn reads(program: &Program, pc: usize, point: i32) -> bool {
    if point < 128 {
        return (program.ascii[2 * pc + (point as usize >> 6)] >> (point & 63)) & 1 != 0;
    }
    let op = program.ops[pc];
    if op <= ANY {
        return op == ANY || point == program.points[pc];
    }
    for pair in program.ranges[program.left[pc]..program.right[pc]]
        .as_chunks::<2>()
        .0
    {
        if point >= pair[0] && point <= pair[1] {
            return op == CLASS;
        }
    }
    op == NOT_CLASS
}

// ---- Byte automaton --------------------------------------------------------

/// The program as a Thompson NFA over bytes for the lazy DFA, as
/// regex-automata's lazy DFA runs one. Node `pc` below the program's length
/// is instruction `pc`; an instruction that reads a character becomes a trie
/// of byte ranges over the UTF-8 forms of its scalars. Node n's edges are
/// those from `at[n]` up to `at[n + 1]`, in priority order: an epsilon edge
/// has `lows` -1. `guards[n]` is 1 for `^` and 2 for `$`.
struct Graph {
    at: Vec<usize>,
    to: Vec<usize>,
    lows: Vec<i32>,
    highs: Vec<i32>,
    guards: Vec<u8>,
}

/// Both directions of the byte automaton and its byte classes.
struct Automaton {
    forward: Graph,
    reverse: Graph,
    nodes: usize,
    classes: [u8; 256],
    reps: Vec<i32>,
}

/// Edges in the order they were made, before `graph` groups them by node.
#[derive(Default)]
struct Edges {
    from: Vec<usize>,
    to: Vec<usize>,
    lows: Vec<i32>,
    highs: Vec<i32>,
}

impl Edges {
    fn add(&mut self, from: usize, low: i32, high: i32, to: usize) {
        self.from.push(from);
        self.to.push(to);
        self.lows.push(low);
        self.highs.push(high);
    }
}

fn automaton(program: &Program) -> Automaton {
    let size = program.ops.len();
    let mut edges = Edges::default();
    let mut guards = Vec::with_capacity(size);
    let mut count = size;
    for pc in 0..size {
        let op = program.ops[pc];
        let mut guard = 0;
        if op <= NOT_CLASS {
            count = add_scalars(&mut edges, count, pc, &scalar_ranges(program, pc));
        } else if op == SPLIT {
            edges.add(pc, -1, -1, program.left[pc]);
            edges.add(pc, -1, -1, program.right[pc]);
        } else if op == JUMP {
            edges.add(pc, -1, -1, program.left[pc]);
        } else if op >= SAVE {
            edges.add(pc, -1, -1, pc + 1);
            if op == BEGIN {
                guard = 1;
            } else if op == END {
                guard = 2;
            }
        }
        guards.push(guard);
    }
    guards.resize(count, 0);
    let reverse = graph(count, &edges, true, guards.clone());
    // Past byte 0 a pattern that starts with `^` can start no match, and the
    // unanchored prefix would only read the rest of the text.
    edges.add(count, -1, -1, 0);
    if !program.anchored {
        edges.add(count, -1, -1, count + 1);
    }
    edges.add(count + 1, 0, 255, count);
    guards.push(0);
    guards.push(0);
    let forward = graph(count + 2, &edges, false, guards);
    // A byte that ends a range ends its class, and so does the one before a
    // range's start.
    let mut ends = [false; 256];
    for (&low, &high) in edges.lows.iter().zip(&edges.highs) {
        if low > 0 {
            ends[(low - 1) as usize] = true;
        }
        if low >= 0 {
            ends[high as usize] = true;
        }
    }
    let mut classes = [0u8; 256];
    let mut reps = vec![0];
    for byte in 0..256 {
        classes[byte] = (reps.len() - 1) as u8;
        if ends[byte] && byte < 255 {
            reps.push(byte as i32 + 1);
        }
    }
    Automaton {
        forward,
        reverse,
        nodes: count,
        classes,
        reps,
    }
}

/// The edges grouped by the node they leave, or, `reversed`, by the node
/// they enter and turned around, each group in the order the edges were
/// made: a stable counting sort.
fn graph(count: usize, edges: &Edges, reversed: bool, guards: Vec<u8>) -> Graph {
    let total = edges.from.len();
    let mut at = vec![0; count + 1];
    for edge in 0..total {
        let owner = if reversed {
            edges.to[edge]
        } else {
            edges.from[edge]
        };
        at[owner + 1] += 1;
    }
    for node in 0..count {
        at[node + 1] += at[node];
    }
    let mut fill = at[..count].to_vec();
    let mut to = vec![0; total];
    let mut lows = vec![0; total];
    let mut highs = vec![0; total];
    for edge in 0..total {
        let (owner, target) = if reversed {
            (edges.to[edge], edges.from[edge])
        } else {
            (edges.from[edge], edges.to[edge])
        };
        let slot = fill[owner];
        fill[owner] += 1;
        to[slot] = target;
        lows[slot] = edges.lows[edge];
        highs[slot] = edges.highs[edge];
    }
    Graph {
        at,
        to,
        lows,
        highs,
        guards,
    }
}

/// The scalars instruction `pc` reads, as sorted, disjoint, inclusive
/// ranges, low then high for each, without the surrogates.
fn scalar_ranges(program: &Program, pc: usize) -> Vec<i32> {
    let op = program.ops[pc];
    if op == CHAR {
        let point = program.points[pc];
        return vec![point, point];
    }
    if op == ANY {
        return vec![0, 9, 11, 0xd7ff, 0xe000, MAX_SCALAR];
    }
    let mut pairs: Vec<(i32, i32)> = program.ranges[program.left[pc]..program.right[pc]]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[low, high]| (low, high))
        .collect();
    pairs.sort();
    let mut merged: Vec<i32> = Vec::new();
    for (low, high) in pairs {
        let last = merged.len();
        if last > 0 && low <= merged[last - 1] + 1 {
            if high > merged[last - 1] {
                merged[last - 1] = high;
            }
        } else {
            merged.push(low);
            merged.push(high);
        }
    }
    if op == NOT_CLASS {
        let mut outside = Vec::new();
        let mut next = 0;
        for pair in merged.as_chunks::<2>().0 {
            if pair[0] > next {
                outside.push(next);
                outside.push(pair[0] - 1);
            }
            next = pair[1] + 1;
        }
        if next <= MAX_SCALAR {
            outside.push(next);
            outside.push(MAX_SCALAR);
        }
        merged = outside;
    }
    let mut scalars = Vec::with_capacity(merged.len() + 2);
    for pair in merged.as_chunks::<2>().0 {
        let (low, high) = (pair[0], pair[1]);
        if high < 0xd800 || low > 0xdfff {
            scalars.push(low);
            scalars.push(high);
        } else {
            if low < 0xd800 {
                scalars.push(low);
                scalars.push(0xd7ff);
            }
            if high > 0xdfff {
                scalars.push(0xe000);
                scalars.push(high);
            }
        }
    }
    scalars
}

/// Adds below node `root` a trie that reads the UTF-8 form of each scalar in
/// `ranges` and leads to `root + 1`, numbering its new nodes from `count`,
/// and returns the count after them. Each range splits into sequences of
/// byte ranges in ascending order, as regex-syntax's Utf8Sequences does, so
/// a sequence shares with the one before it a prefix of equal ranges or
/// none, and the trie needs only the previous sequence's path.
fn add_scalars(edges: &mut Edges, count: usize, root: usize, ranges: &[i32]) -> usize {
    let mut nodes = count;
    let mut last: Vec<i32> = Vec::new();
    let mut path = vec![root];
    let mut pending: Vec<i32> = Vec::new();
    for pair in ranges.as_chunks::<2>().0 {
        pending.push(pair[0]);
        pending.push(pair[1]);
        while pending.len() >= 2 {
            let high = pending.pop().expect("high");
            let low = pending.pop().expect("low");
            let cut = utf8_cut(low, high);
            if cut < high {
                pending.extend_from_slice(&[cut + 1, high, low, cut]);
                continue;
            }
            let width = scalar_bytes(low);
            let mut common = 0;
            while common + 1 < width
                && 2 * common < last.len()
                && last[2 * common] == utf8_byte(low, width, common)
                && last[2 * common + 1] == utf8_byte(high, width, common)
            {
                common += 1;
            }
            last.truncate(2 * common);
            path.truncate(common + 1);
            for depth in common..width {
                let lo = utf8_byte(low, width, depth);
                let hi = utf8_byte(high, width, depth);
                let target = if depth + 1 < width {
                    nodes += 1;
                    nodes - 1
                } else {
                    root + 1
                };
                edges.add(path[depth], lo, hi, target);
                last.push(lo);
                last.push(hi);
                path.push(target);
            }
        }
    }
    nodes
}

/// Where `low..=high` must split for its UTF-8 forms to be one sequence of
/// byte ranges: the end of its first part, or `high` when it need not.
fn utf8_cut(low: i32, high: i32) -> i32 {
    for max in [0x7f, 0x7ff, 0xffff] {
        if low <= max && max < high {
            return max;
        }
    }
    if high <= 0x7f {
        return high;
    }
    for shift in [6, 12, 18] {
        let mask = (1 << shift) - 1;
        if (low >> shift) != (high >> shift) {
            if low & mask != 0 {
                return low | mask;
            }
            if high & mask != mask {
                return ((high >> shift) << shift) - 1;
            }
        }
    }
    high
}

/// Byte `index` of the `width`-byte UTF-8 form of scalar `point`.
fn utf8_byte(point: i32, width: usize, index: usize) -> i32 {
    if width == 1 {
        return point;
    }
    if index == 0 {
        let lead = [0, 0, 0xc0, 0xe0, 0xf0][width];
        return lead | (point >> (6 * (width - 1)));
    }
    0x80 | ((point >> (6 * (width - 1 - index))) & 0x3f)
}

/// The length of a scalar's UTF-8 form.
fn scalar_bytes(point: i32) -> usize {
    if point < 0x80 {
        1
    } else if point < 0x800 {
        2
    } else if point < 0x10000 {
        3
    } else {
        4
    }
}

// ---- Prefilter -------------------------------------------------------------

/// Every match that starts at byte s holds `literal` at a byte from s + `lo`
/// up to s + `hi` (`hi` -1 when there is no bound), unless `literal` is
/// empty. `firsts` is the set of bytes a match can start with, or empty when
/// it would skip too little.
#[derive(Clone)]
struct Prefilter {
    literal: Vec<u8>,
    lo: usize,
    hi: i64,
    firsts: Option<[u64; 4]>,
}

/// What every match of a piece of the tree has, in bytes: at least `min` and
/// at most `max` of them (-1 for no bound); `exact`, its text when it can
/// match no other; `prefix`, the text it starts with; `literal`, a text it
/// holds from `lo` up to `hi` bytes after its start; and `firsts`, the first
/// bytes of its nonempty matches.
struct Summary {
    min: i64,
    max: i64,
    exact: Option<Vec<u8>>,
    prefix: Vec<u8>,
    literal: Vec<u8>,
    lo: i64,
    hi: i64,
    firsts: [u64; 4],
}

fn prefilter(node: &Node) -> Prefilter {
    let summary = summarize(node);
    if summary.min == 0 {
        // An empty match holds no literal and has no first byte.
        return Prefilter {
            literal: Vec::new(),
            lo: 0,
            hi: 0,
            firsts: None,
        };
    }
    let bits: u32 = summary.firsts.iter().map(|word| word.count_ones()).sum();
    Prefilter {
        literal: summary.literal,
        lo: summary.lo as usize,
        hi: summary.hi,
        // A set this full skips too little to pay for testing each byte.
        firsts: if bits >= 128 {
            None
        } else {
            Some(summary.firsts)
        },
    }
}

/// How common a byte is in typical text, 0 rarest to 255 most common:
/// memchr's background distribution (arch/all/packedpair/default_rank.rs).
/// Every byte from 0xC0 up ranks 255.
const RANK: [u8; 192] = [
    0x37, 0x34, 0x33, 0x32, 0x31, 0x30, 0x2f, 0x2e, 0x2d, 0x67, 0xf2, 0x42, 0x43, 0xe5, 0x2c, 0x2b,
    0x2a, 0x29, 0x28, 0x27, 0x26, 0x25, 0x24, 0x23, 0x22, 0x21, 0x38, 0x20, 0x1f, 0x1e, 0x1d, 0x1c,
    0xff, 0x94, 0xa4, 0x95, 0x88, 0xa0, 0x9b, 0xad, 0xdd, 0xde, 0x86, 0x7a, 0xe8, 0xca, 0xd7, 0xe0,
    0xd0, 0xdc, 0xcc, 0xbb, 0xb7, 0xb3, 0xb1, 0xa8, 0xb2, 0xc8, 0xe2, 0xc3, 0x9a, 0xb8, 0xae, 0x7e,
    0x78, 0xbf, 0x9d, 0xc2, 0xaa, 0xbd, 0xa2, 0xa1, 0x96, 0xc1, 0x8e, 0x89, 0xab, 0xb0, 0xb9, 0xa7,
    0xba, 0x70, 0xaf, 0xc0, 0xbc, 0x9c, 0x8c, 0x8f, 0x7b, 0x85, 0x80, 0x93, 0x8a, 0x92, 0x72, 0xdf,
    0x97, 0xf9, 0xd8, 0xee, 0xec, 0xfd, 0xe3, 0xda, 0xe6, 0xf7, 0x87, 0xb4, 0xf1, 0xe9, 0xf6, 0xf4,
    0xe7, 0x8b, 0xf5, 0xf3, 0xfb, 0xeb, 0xc9, 0xc4, 0xf0, 0xd6, 0x98, 0xb6, 0xcd, 0xb5, 0x7f, 0x1b,
    0xd4, 0xd3, 0xd2, 0xd5, 0xe4, 0xc5, 0xa9, 0x9f, 0x83, 0xac, 0x69, 0x50, 0x62, 0x60, 0x61, 0x51,
    0xcf, 0x91, 0x74, 0x73, 0x90, 0x82, 0x99, 0x79, 0x6b, 0x84, 0x6d, 0x6e, 0x7c, 0x6f, 0x52, 0x6c,
    0x76, 0x8d, 0x71, 0x81, 0x77, 0x7d, 0xa5, 0x75, 0x5c, 0x6a, 0x53, 0x48, 0x63, 0x5d, 0x41, 0x4f,
    0xa6, 0xed, 0xa3, 0xc7, 0xbe, 0xe1, 0xd1, 0xcb, 0xc6, 0xd9, 0xdb, 0xce, 0xea, 0xf8, 0x9e, 0xef,
];

fn byte_rank(byte: u8) -> u8 {
    if byte >= 192 {
        255
    } else {
        RANK[byte as usize]
    }
}

/// The offsets of the two rarest bytes among the first 255 of `literal`,
/// the first the rarer, as memchr's packed pair picks them
/// (Pair::with_ranker). (0, 0) for a literal under two bytes.
fn rare_pair(literal: &[u8]) -> (usize, usize) {
    if literal.len() < 2 {
        return (0, 0);
    }
    let (mut first, mut second) = if byte_rank(literal[1]) < byte_rank(literal[0]) {
        (1, 0)
    } else {
        (0, 1)
    };
    for (index, &byte) in literal.iter().enumerate().take(255).skip(2) {
        let rank = byte_rank(byte);
        if rank < byte_rank(literal[first]) {
            second = first;
            first = index;
        } else if byte != literal[first] && rank < byte_rank(literal[second]) {
            second = index;
        }
    }
    (first, second)
}

const NO_BYTES: [u64; 4] = [0; 4];

fn add_bytes(set: &mut [u64; 4], low: i32, high: i32) {
    for byte in low..=high {
        set[(byte / 64) as usize] |= 1 << (byte % 64);
    }
}

fn union(left: [u64; 4], right: [u64; 4]) -> [u64; 4] {
    [
        left[0] | right[0],
        left[1] | right[1],
        left[2] | right[2],
        left[3] | right[3],
    ]
}

/// A sum of lengths, -1 when either has no bound.
fn plus(left: i64, right: i64) -> i64 {
    if left < 0 || right < 0 {
        -1
    } else {
        left + right
    }
}

/// Whether `literal`, within `hi` bytes of a match's start, makes a better
/// prefilter than `best` within `best_hi`: a bounded place first, since it
/// lets a search jump, then the longer.
fn prefer(literal: &[u8], hi: i64, best: &[u8], best_hi: i64) -> bool {
    if literal.is_empty() {
        return false;
    }
    if best.is_empty() {
        return true;
    }
    if (hi >= 0) != (best_hi >= 0) {
        return hi >= 0;
    }
    literal.len() > best.len()
}

fn exact_summary(text: Vec<u8>, firsts: [u64; 4]) -> Summary {
    let size = text.len() as i64;
    Summary {
        min: size,
        max: size,
        exact: Some(text.clone()),
        prefix: text.clone(),
        literal: text,
        lo: 0,
        hi: 0,
        firsts,
    }
}

fn open_summary(min: i64, max: i64, firsts: [u64; 4]) -> Summary {
    Summary {
        min,
        max,
        exact: None,
        prefix: Vec::new(),
        literal: Vec::new(),
        lo: 0,
        hi: 0,
        firsts,
    }
}

fn summarize(node: &Node) -> Summary {
    match node {
        Node::Empty | Node::Begin | Node::End | Node::Assert(_) => {
            exact_summary(Vec::new(), NO_BYTES)
        }
        Node::Literal(value) => {
            let mut buffer = [0; 4];
            let text = value.encode_utf8(&mut buffer).as_bytes().to_vec();
            let mut firsts = NO_BYTES;
            add_bytes(&mut firsts, text[0] as i32, text[0] as i32);
            exact_summary(text, firsts)
        }
        Node::AnyChar => {
            // Any scalar but a newline.
            let mut firsts = NO_BYTES;
            add_bytes(&mut firsts, 0, 9);
            add_bytes(&mut firsts, 11, 127);
            add_bytes(&mut firsts, 192, 255);
            open_summary(1, 4, firsts)
        }
        Node::Class(items, negated) => class_summary(&class_ranges(items), *negated),
        Node::Group(body, _) => summarize(body),
        Node::Concat(items) => concat_summary(items),
        Node::Alternate(branches) => alternate_summary(branches),
        Node::Repeat(body, min, max, _) => repeat_summary(summarize(body), *min, *max),
    }
}

/// A class's first bytes are the UTF-8 first bytes of the scalars in its
/// ranges. For a negated class they are every first byte but the ASCII ones
/// the ranges name.
fn class_summary(ranges: &[i32], negated: bool) -> Summary {
    let mut firsts = NO_BYTES;
    if negated {
        for byte in 0..128 {
            let inside = ranges
                .as_chunks::<2>()
                .0
                .iter()
                .any(|&[low, high]| byte >= low && byte <= high);
            if !inside {
                add_bytes(&mut firsts, byte, byte);
            }
        }
        add_bytes(&mut firsts, 192, 255);
        return open_summary(1, 4, firsts);
    }
    let mut min = 4;
    let mut max = 1;
    for pair in ranges.as_chunks::<2>().0 {
        let (low, high) = (pair[0], pair[1]);
        min = min.min(scalar_bytes(low) as i64);
        max = max.max(scalar_bytes(high) as i64);
        if low < 128 {
            add_bytes(&mut firsts, low, high.min(127));
        }
        add_leads(&mut firsts, low, high, 128, 2047, 64, 192);
        add_leads(&mut firsts, low, high, 2048, 65535, 4096, 224);
        add_leads(&mut firsts, low, high, 65536, MAX_SCALAR, 262144, 240);
    }
    open_summary(min, max, firsts)
}

/// The first bytes of the scalars from `low` to `high` that UTF-8 writes
/// with the same length, those from `first` to `last`.
fn add_leads(set: &mut [u64; 4], low: i32, high: i32, first: i32, last: i32, unit: i32, base: i32) {
    let from = low.max(first);
    let to = high.min(last);
    if from <= to {
        add_bytes(set, base + from / unit, base + to / unit);
    }
}

/// Items in sequence: a run of exact items and the prefix of the item after
/// it form one literal.
fn concat_summary(items: &[Node]) -> Summary {
    let mut min = 0;
    let mut max = 0;
    let mut literal: Vec<u8> = Vec::new();
    let mut lo = 0;
    let mut hi = 0;
    let mut run: Vec<u8> = Vec::new();
    let mut run_lo = 0;
    let mut run_hi = 0;
    let mut head: Vec<u8> = Vec::new();
    let mut open = true;
    let mut exact = true;
    let mut firsts = NO_BYTES;
    for item in items {
        let summary = summarize(item);
        if min == 0 {
            firsts = union(firsts, summary.firsts);
        }
        if !summary.literal.is_empty()
            && prefer(&summary.literal, plus(max, summary.hi), &literal, hi)
        {
            literal = summary.literal.clone();
            lo = min + summary.lo;
            hi = plus(max, summary.hi);
        }
        match &summary.exact {
            Some(text) => {
                run.extend_from_slice(text);
                if open {
                    head.extend_from_slice(text);
                }
            }
            None => {
                exact = false;
                run.extend_from_slice(&summary.prefix);
                if prefer(&run, run_hi, &literal, hi) {
                    literal = run.clone();
                    lo = run_lo;
                    hi = run_hi;
                }
                if open {
                    head.extend_from_slice(&summary.prefix);
                    open = false;
                }
                run.clear();
                run_lo = min + summary.min;
                run_hi = plus(max, summary.max);
            }
        }
        min += summary.min;
        max = plus(max, summary.max);
    }
    if prefer(&run, run_hi, &literal, hi) {
        literal = run;
        lo = run_lo;
        hi = run_hi;
    }
    Summary {
        min,
        max,
        exact: if exact { Some(head.clone()) } else { None },
        prefix: head,
        literal,
        lo,
        hi,
        firsts,
    }
}

/// Alternatives: a literal is required only when every alternative holds it,
/// and the alternatives' common prefix is one too.
fn alternate_summary(branches: &[Node]) -> Summary {
    let mut summary = summarize(&branches[0]);
    for branch in &branches[1..] {
        let other = summarize(branch);
        summary.min = summary.min.min(other.min);
        summary.max = if summary.max < 0 || other.max < 0 {
            -1
        } else {
            summary.max.max(other.max)
        };
        if summary.exact != other.exact {
            summary.exact = None;
        }
        let common = common_prefix(&summary.prefix, &other.prefix);
        summary.prefix.truncate(common);
        if !summary.literal.is_empty() && summary.literal == other.literal {
            summary.lo = summary.lo.min(other.lo);
            summary.hi = if summary.hi < 0 || other.hi < 0 {
                -1
            } else {
                summary.hi.max(other.hi)
            };
        } else {
            summary.literal.clear();
        }
        summary.firsts = union(summary.firsts, other.firsts);
    }
    if prefer(&summary.prefix, 0, &summary.literal, summary.hi) {
        summary.literal = summary.prefix.clone();
        summary.lo = 0;
        summary.hi = 0;
    }
    summary
}

/// The length of the longest common prefix that ends at a scalar boundary.
fn common_prefix(left: &[u8], right: &[u8]) -> usize {
    let mut size = left.iter().zip(right).take_while(|(a, b)| a == b).count();
    while size > 0 && size < left.len() && continuation(left[size]) {
        size -= 1;
    }
    size
}

/// A repetition: with at least one copy, the first copy's literal at the
/// start, or all the required copies of an exact body.
fn repeat_summary(body: Summary, min: usize, max: Option<usize>) -> Summary {
    let low = body.min * min as i64;
    let high = match max {
        Some(count) if count == 0 || body.max == 0 => 0,
        Some(count) if body.max > 0 => body.max * count as i64,
        None if body.max == 0 => 0,
        _ => -1,
    };
    if min == 0 {
        return open_summary(low, high, body.firsts);
    }
    match body.exact {
        Some(text) => {
            let whole = text.repeat(min);
            Summary {
                min: low,
                max: high,
                exact: if max == Some(min) {
                    Some(whole.clone())
                } else {
                    None
                },
                prefix: whole.clone(),
                literal: whole,
                lo: 0,
                hi: 0,
                firsts: body.firsts,
            }
        }
        None => Summary {
            min: low,
            max: high,
            exact: None,
            ..body
        },
    }
}

fn continuation(byte: u8) -> bool {
    (128..192).contains(&byte)
}

// ---- Literal search --------------------------------------------------------

/// The first `needle` byte at or after `from`, eight bytes a step (the
/// zero-byte test of memchr's fallback).
fn find_byte(text: &[u8], needle: u8, from: usize) -> Option<usize> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    let repeated = LO * needle as u64;
    let mut at = from;
    while at + 8 <= text.len() {
        let word = u64::from_le_bytes(text[at..at + 8].try_into().expect("eight bytes")) ^ repeated;
        let zero = word.wrapping_sub(LO) & !word & HI;
        if zero != 0 {
            return Some(at + (zero.trailing_zeros() / 8) as usize);
        }
        at += 8;
    }
    text[at.min(text.len())..]
        .iter()
        .position(|&byte| byte == needle)
        .map(|offset| at + offset)
}

/// The starts from `base` to `base + 15` whose bytes at offsets `rare1` and
/// `rare2` are `byte1` and `byte2`, one bit a start.
#[inline(always)]
fn pair_hits(text: &[u8], base: usize, rare1: usize, rare2: usize, byte1: u8, byte2: u8) -> u32 {
    let one: &[u8; 16] = text[base + rare1..base + rare1 + 16]
        .try_into()
        .expect("sixteen bytes");
    let two: &[u8; 16] = text[base + rare2..base + rare2 + 16]
        .try_into()
        .expect("sixteen bytes");
    let mut hits = 0u32;
    for lane in 0..16 {
        hits |= (((one[lane] == byte1) & (two[lane] == byte2)) as u32) << lane;
    }
    hits
}

/// The first start among `hits`, lanes from `base`, none before `from` or
/// past `last`, where `literal` is.
#[inline(never)]
fn pair_check(
    text: &[u8],
    literal: &[u8],
    mut hits: u32,
    base: usize,
    from: usize,
    last: usize,
) -> Option<usize> {
    while hits != 0 {
        let start = base + hits.trailing_zeros() as usize;
        hits &= hits - 1;
        if start >= from && start <= last && text[start..start + literal.len()] == *literal {
            return Some(start);
        }
    }
    None
}

/// The first `literal` at or after byte `from`, with `rare1` and `rare2` the
/// offsets of its packed pair. A longer literal is memchr's packed pair
/// (arch/generic/packedpair.rs, Finder::find): each step compares the
/// literal's two rarest bytes at their offsets from 16 starts at once, and
/// only a start where both agree compares the whole literal. Where fewer
/// than 16 starts are left, the last step is the 16 starts that end there.
fn find_literal(
    text: &[u8],
    literal: &[u8],
    rare1: usize,
    rare2: usize,
    from: usize,
) -> Option<usize> {
    let size = text.len();
    let width = literal.len();
    if width == 1 {
        return find_byte(text, literal[0], from);
    }
    if from > size || width > size - from {
        return None;
    }
    let byte1 = literal[rare1];
    let byte2 = literal[rare2];
    let last = size - width;
    let reach = rare1.max(rare2) + 16;
    let mut at = from;
    if size - from >= reach {
        // The last start a step can load 16 starts from.
        let limit = size - reach.max(width);
        while at + 16 <= limit {
            let first = pair_hits(text, at, rare1, rare2, byte1, byte2);
            let second = pair_hits(text, at + 16, rare1, rare2, byte1, byte2);
            if first | second != 0 {
                if let Some(found) = pair_check(text, literal, first, at, at, last) {
                    return Some(found);
                }
                if let Some(found) = pair_check(text, literal, second, at + 16, at, last) {
                    return Some(found);
                }
            }
            at += 32;
        }
        while at <= limit {
            let hits = pair_hits(text, at, rare1, rare2, byte1, byte2);
            if let Some(found) = pair_check(text, literal, hits, at, at, last) {
                return Some(found);
            }
            at += 16;
        }
        if at > last {
            return None;
        }
        let hits = pair_hits(text, limit, rare1, rare2, byte1, byte2);
        return pair_check(text, literal, hits, limit, at, last);
    }
    while at <= last {
        if text[at + rare1] == byte1
            && text[at + rare2] == byte2
            && text[at..at + width] == *literal
        {
            return Some(at);
        }
        at += 1;
    }
    None
}

// ---- Lazy DFA --------------------------------------------------------------

/// A transition not computed yet, and the mark of a state that stops the
/// scan loop.
const UNKNOWN: u32 = 1 << 29;
const SPECIAL: u32 = 1 << 28;
/// The cache entries a DFA may use: 2^18 four-byte entries, a mebibyte for
/// each direction, half of regex-automata's default.
const CACHE_LIMIT: usize = 262144;

// State flags.
const MATCH: u8 = 1;
const TAGGED_START: u8 = 2;
const DEAD: u8 = 4;

/// The fixed part of one direction of the lazy DFA.
struct Shape {
    graph: Graph,
    nodes: usize,
    accept: usize,
    forward: bool,
    /// The guard whose failure becomes a marker: `$` going forward, `^` back.
    late: u8,
}

/// The closure's scratch: a sparse set of the nodes it has visited, and its
/// stack.
struct Scratch {
    dense: Vec<usize>,
    sparse: Vec<usize>,
    stack: Vec<usize>,
}

/// One direction of the lazy DFA, as regex-automata's hybrid DFA builds one
/// (src/hybrid/dfa.rs): a state is the list of nodes the search's threads
/// wait at, and its transitions are computed the first time a search takes
/// them. The forward DFA keeps a state's nodes in priority order and drops
/// those after `accept`, so the last match it sees is the one the Pike VM
/// picks; the reverse DFA keeps every thread and sorts its nodes.
///
/// State s's transition on byte class c is `trans[s * stride + c]`, the next
/// state's row plus SPECIAL when that state is dead, a match, or the start
/// the prefilter skips from, and UNKNOWN before it is computed. When a new
/// state would take the entries in use past CACHE_LIMIT, the cache is
/// cleared, once in a search; when it fills again the search gives up and
/// the Pike VM runs it.
struct Dfa {
    shape: Shape,
    scratch: Scratch,
    classes: [u8; 256],
    reps: Vec<i32>,
    stride: usize,
    /// The start states' nodes: 0 where the edge guard holds (`^` at byte 0
    /// going forward, `$` at the end going back), 1 elsewhere.
    starts: [Vec<usize>; 2],
    tagged: bool,
    cleared: bool,
    cache: Cache,
}

struct Cache {
    trans: Vec<u32>,
    flags: Vec<u8>,
    /// Each state's end-of-input transition, 4 a state by whether the begin
    /// and end guards hold: 0 not computed, 1 no match, 2 a match.
    ends: Vec<u8>,
    hashes: Vec<u32>,
    sets: Vec<usize>,
    set_at: Vec<usize>,
    table: Vec<usize>,
    start_codes: [u32; 2],
}

/// Adds to `set` the nodes the threads reach from `node` without reading a
/// byte, in priority order, with `seen` nodes visited so far in this step,
/// and returns the count visited after. A node is kept when it reads a byte,
/// is `accept`, or is a guard's marker. Reaching `accept` going forward ends
/// the walk: the threads still on the stack rank below it.
#[allow(clippy::too_many_arguments)]
fn close(
    shape: &Shape,
    scratch: &mut Scratch,
    set: &mut Vec<usize>,
    seen: usize,
    node: usize,
    begin: bool,
    end: bool,
) -> usize {
    let graph = &shape.graph;
    let mut count = seen;
    scratch.stack.clear();
    scratch.stack.push(node);
    while let Some(here) = scratch.stack.pop() {
        let place = scratch.sparse[here];
        if place < count && scratch.dense[place] == here {
            continue;
        }
        scratch.sparse[here] = count;
        scratch.dense[count] = here;
        count += 1;
        let guard = graph.guards[here];
        if (guard == 1 && !begin) || (guard == 2 && !end) {
            if guard == shape.late {
                set.push(shape.nodes + here);
            }
            continue;
        }
        if here == shape.accept {
            set.push(here);
            if shape.forward {
                return count;
            }
        }
        let mut reads = false;
        for edge in (graph.at[here]..graph.at[here + 1]).rev() {
            if graph.lows[edge] < 0 {
                scratch.stack.push(graph.to[edge]);
            } else {
                reads = true;
            }
        }
        if reads && here != shape.accept {
            set.push(here);
        }
    }
    count
}

impl Dfa {
    fn new(
        graph: Graph,
        classes: [u8; 256],
        reps: &[i32],
        start: usize,
        accept: usize,
        forward: bool,
        tagged: bool,
    ) -> Self {
        let count = graph.at.len() - 1;
        let edges = graph.to.len();
        let mut dfa = Dfa {
            shape: Shape {
                graph,
                nodes: count,
                accept,
                forward,
                late: if forward { 2 } else { 1 },
            },
            scratch: Scratch {
                dense: vec![0; count],
                sparse: vec![0; count],
                stack: Vec::with_capacity(edges + 1),
            },
            classes,
            reps: reps.to_vec(),
            stride: reps.len(),
            starts: [Vec::new(), Vec::new()],
            tagged,
            cleared: false,
            cache: Cache {
                trans: Vec::new(),
                flags: Vec::new(),
                ends: Vec::new(),
                hashes: Vec::new(),
                sets: Vec::new(),
                set_at: Vec::new(),
                table: vec![0; 64],
                start_codes: [UNKNOWN; 2],
            },
        };
        for (variant, guard) in [true, false].into_iter().enumerate() {
            let mut set = Vec::new();
            close(
                &dfa.shape,
                &mut dfa.scratch,
                &mut set,
                0,
                start,
                forward && guard,
                !forward && guard,
            );
            if !forward {
                set.sort();
            }
            dfa.starts[variant] = set;
        }
        dfa.reset();
        dfa
    }

    /// Empties the cache but for the dead state, state 0, whose list is
    /// empty.
    fn reset(&mut self) {
        let cache = &mut self.cache;
        cache.trans.clear();
        cache.flags.clear();
        cache.ends.clear();
        cache.hashes.clear();
        cache.sets.clear();
        cache.set_at.clear();
        cache.set_at.push(0);
        cache.table.fill(0);
        cache.start_codes = [UNKNOWN; 2];
        self.intern(&[]);
    }

    fn code_of(&self, id: usize) -> u32 {
        let row = (id * self.stride) as u32;
        if self.cache.flags[id] != 0 {
            row + SPECIAL
        } else {
            row
        }
    }

    /// The code of the state whose nodes are `set`, added when it is new, or
    /// UNKNOWN when it does not fit in the cache.
    fn intern(&mut self, set: &[usize]) -> u32 {
        let mut hash: u32 = 2166136261;
        for &node in set {
            hash = (hash ^ node as u32).wrapping_mul(16777619);
        }
        let cache = &mut self.cache;
        let mut mask = cache.table.len() - 1;
        let mut slot = hash as usize & mask;
        while cache.table[slot] != 0 {
            let id = cache.table[slot] - 1;
            if cache.hashes[id] == hash
                && cache.sets[cache.set_at[id]..cache.set_at[id + 1]] == *set
            {
                return self.code_of(id);
            }
            slot = (slot + 1) & mask;
        }
        let stride = self.stride;
        if cache.trans.len() + cache.sets.len() + cache.table.len() + set.len() + stride
            > CACHE_LIMIT
        {
            return UNKNOWN;
        }
        let id = cache.hashes.len();
        cache.sets.extend_from_slice(set);
        cache.set_at.push(cache.sets.len());
        cache.hashes.push(hash);
        cache.trans.resize(cache.trans.len() + stride, UNKNOWN);
        let mut flag = if set.is_empty() { DEAD } else { 0 };
        if set.contains(&self.shape.accept) {
            flag |= MATCH;
        }
        if self.tagged && self.starts[1] == set {
            flag |= TAGGED_START;
        }
        cache.flags.push(flag);
        cache.ends.extend_from_slice(&[0; 4]);
        cache.table[slot] = id + 1;
        if 2 * (id + 1) > cache.table.len() {
            // Twice the size, and every state put back in its new place.
            let size = 2 * cache.table.len();
            mask = size - 1;
            cache.table.clear();
            cache.table.resize(size, 0);
            for state in 0..=id {
                let mut place = cache.hashes[state] as usize & mask;
                while cache.table[place] != 0 {
                    place = (place + 1) & mask;
                }
                cache.table[place] = state + 1;
            }
        }
        self.code_of(id)
    }

    /// The code of start state `variant`.
    fn start_code(&mut self, variant: usize) -> u32 {
        let known = self.cache.start_codes[variant];
        if known != UNKNOWN {
            return known;
        }
        let set = std::mem::take(&mut self.starts[variant]);
        let mut found = self.intern(&set);
        if found == UNKNOWN && !self.cleared {
            self.reset();
            self.cleared = true;
            found = self.intern(&set);
        }
        self.starts[variant] = set;
        if found != UNKNOWN {
            self.cache.start_codes[variant] = found;
        }
        found
    }

    /// The code of the state that state `id` goes to on byte class `class`,
    /// computed and kept, or UNKNOWN when the cache gave out.
    fn transition(&mut self, id: usize, class: usize) -> u32 {
        let byte = self.reps[class];
        let mut set = Vec::new();
        let mut seen = 0;
        {
            let Dfa {
                shape,
                scratch,
                cache,
                ..
            } = &mut *self;
            let graph = &shape.graph;
            'nodes: for &node in &cache.sets[cache.set_at[id]..cache.set_at[id + 1]] {
                if node >= shape.nodes {
                    continue;
                }
                for edge in graph.at[node]..graph.at[node + 1] {
                    let low = graph.lows[edge];
                    if low >= 0 && byte >= low && byte <= graph.highs[edge] {
                        seen = close(shape, scratch, &mut set, seen, graph.to[edge], false, false);
                        if shape.forward && set.last() == Some(&shape.accept) {
                            break 'nodes;
                        }
                    }
                }
            }
        }
        if !self.shape.forward {
            set.sort();
        }
        let found = self.intern(&set);
        if found == UNKNOWN && !self.cleared {
            // The state left is gone with the cache, so the transition is
            // not kept.
            self.reset();
            self.cleared = true;
            return self.intern(&set);
        }
        if found != UNKNOWN {
            self.cache.trans[id * self.stride + class] = found;
        }
        found
    }

    /// Whether state `id` reaches `accept` where the search ends, there
    /// being where its markers' guards may hold. Computed once a state.
    fn ends_matching(&mut self, id: usize, begin: bool, end: bool) -> bool {
        let key = 4 * id + if begin { 2 } else { 0 } + if end { 1 } else { 0 };
        let known = self.cache.ends[key];
        if known != 0 {
            return known == 2;
        }
        let mut set = Vec::new();
        let mut seen = 0;
        let Dfa {
            shape,
            scratch,
            cache,
            ..
        } = &mut *self;
        for &node in &cache.sets[cache.set_at[id]..cache.set_at[id + 1]] {
            if node >= shape.nodes {
                seen = close(
                    shape,
                    scratch,
                    &mut set,
                    seen,
                    node - shape.nodes,
                    begin,
                    end,
                );
            }
        }
        let matching = set.contains(&shape.accept);
        cache.ends[key] = if matching { 2 } else { 1 };
        matching
    }
}

// ---- Search state ----------------------------------------------------------

/// The state of the searches of one call: the thread lists, the stack of the
/// epsilon walk, and the slots, allocated once and reused by every search
/// that call makes.
struct Vm {
    size: usize,
    slot_count: usize,
    /// The Pike VM's two thread lists: the instructions that wait for the
    /// next character or are `Done`, in priority order. The list at side 0
    /// uses the first `width` entries of `dense` and `rows`, the one at side
    /// `width` the rest. `seen[pc]` is the stamp of the last list the walk
    /// reached pc for, so starting a list clears nothing.
    dense: Vec<usize>,
    seen: Vec<i64>,
    stamp: i64,
    /// The slot table: row r is `slots` from r * slot_count. `rows[side +
    /// pc]` is the row of the thread at pc, and `free` up to `spare` holds
    /// the rows no thread owns. A step hands its thread's row to the last
    /// thread its walk adds and copies it only for the others (RE2's nfa.cc).
    slots: Vec<i64>,
    rows: Vec<usize>,
    free: Vec<usize>,
    spare: usize,
    kept: bool,
    /// The epsilon walk's stack: an entry of at least 0 is an instruction to
    /// visit; an entry -1 - s puts `values` at the same place back into slot
    /// s.
    stack: Vec<i64>,
    values: Vec<i64>,
    scratch: Vec<i64>,
    /// The backtracker's visited set, one bit per marked instruction and
    /// byte of its span, byte-major, and its trail.
    visited: Vec<u64>,
    clean: usize,
    trail: Vec<i64>,
    /// The slots of the match the last search found.
    found: Vec<i64>,
    /// Where the next search of `advance` starts, where the last match ended
    /// (-1 before the first), and whether the series is over.
    from: usize,
    last_end: i64,
    finished: bool,
    /// Whether the prefilter has anything to skip with, and the last search
    /// for its literal: the first one at or after `hit_from` is at `hit`.
    /// The literal lets a match start from `near_from` to `near_until`.
    filtered: bool,
    hit_from: usize,
    hit: i64,
    near_from: i64,
    near_until: i64,
}

impl Vm {
    fn blank(program: &Program, filter: &Prefilter) -> Self {
        let width = program.ops.len();
        Vm {
            size: 0,
            slot_count: 0,
            dense: vec![0; 2 * width],
            seen: vec![-1; width],
            stamp: 0,
            slots: Vec::new(),
            rows: vec![0; 2 * width],
            free: vec![0; 2 * width + 1],
            spare: 0,
            kept: false,
            stack: vec![-1; width + 1],
            values: vec![-1; width + 1],
            scratch: Vec::new(),
            visited: Vec::new(),
            clean: 0,
            trail: Vec::new(),
            found: Vec::new(),
            from: 0,
            last_end: -1,
            finished: false,
            // A pattern anchored at byte 0 tries only there.
            filtered: !program.anchored && (!filter.literal.is_empty() || filter.firsts.is_some()),
            hit_from: 1,
            hit: -1,
            near_from: 0,
            near_until: -1,
        }
    }

    /// Readies the VM for a call on a text of `size` bytes with `slot_count`
    /// slots a thread, the prefilter's literal first at byte `first`.
    fn ready(&mut self, width: usize, size: usize, slot_count: usize, first: i64) {
        self.size = size;
        self.slot_count = slot_count;
        let need = (2 * width + 1) * slot_count;
        if self.slots.len() < need {
            self.slots.resize(need, -1);
        }
        if self.scratch.len() < slot_count {
            self.scratch.resize(slot_count, -1);
        }
        self.found.clear();
        self.found.resize(slot_count, -1);
        self.from = 0;
        self.last_end = -1;
        self.finished = false;
        self.hit_from = 0;
        self.hit = first;
        self.near_from = 0;
        self.near_until = -1;
    }
}

/// One call's search: the regex, its VM, and the text.
struct Search<'r, 'v, 't> {
    re: &'r Regex,
    vm: &'v mut Vm,
    text: &'t [u8],
}

/// The byte length of the UTF-8 scalar whose first byte is `lead`.
fn scalar_width(lead: u8) -> usize {
    if lead < 0x80 {
        1
    } else if lead < 0xe0 {
        2
    } else if lead < 0xf0 {
        3
    } else {
        4
    }
}

/// The code point of the scalar from byte `at` up to `after`, whose first
/// byte is `lead`, at least 128.
#[inline(always)]
fn scalar_point(text: &[u8], at: usize, after: usize, lead: u8) -> i32 {
    let mut point = lead as i32
        - if lead < 0xe0 {
            0xc0
        } else if lead < 0xf0 {
            0xe0
        } else {
            0xf0
        };
    for &byte in &text[at + 1..after] {
        point = point * 64 + byte as i32 - 128;
    }
    point
}

/// The byte at `at`, or 256 at the text's end, as `may_step` reads it.
#[inline(always)]
fn next_byte(text: &[u8], at: usize) -> usize {
    text.get(at).map_or(256, |&byte| byte as usize)
}

/// Assertions read neighboring ASCII bytes only.
fn assertion(kind: i32, text: &[u8], at: usize) -> bool {
    let size = text.len();
    match kind {
        0 => at == 0 || text[at - 1] == b'\n',
        1 => at == size || text[at] == b'\n',
        _ => {
            let before = at > 0 && word_byte(text[at - 1]);
            let after = at < size && word_byte(text[at]);
            (before != after) == (kind == 2)
        }
    }
}

fn word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

impl Search<'_, '_, '_> {
    fn program(&self) -> &Program {
        &self.re.program
    }

    // -- Prefilter --

    /// The first byte at or after `at` where the prefilter lets a match
    /// start, or -1 when none can start there or later.
    fn next_start(&mut self, at: usize) -> i64 {
        let filter = &self.re.filter;
        let size = self.vm.size;
        let width = filter.literal.len();
        let mut position = at;
        loop {
            if width > 0 && !self.literal_near(position) {
                if position + filter.lo + width > size || self.vm.hit < 0 {
                    return -1;
                }
                // The next literal is more than `hi` bytes ahead, and a
                // match starts at most that far before it: go there, backed
                // up to the first byte of a scalar.
                let mut earliest = self.vm.hit as usize - filter.hi as usize;
                while continuation(self.text[earliest]) {
                    earliest -= 1;
                }
                position = earliest;
            }
            let Some(firsts) = filter.firsts else {
                return position as i64;
            };
            let mut next = position;
            while next < size {
                let byte = self.text[next];
                if (firsts[(byte >> 6) as usize] >> (byte & 63)) & 1 != 0 {
                    break;
                }
                next += 1;
            }
            if next >= size {
                return -1;
            }
            if next == position || width == 0 {
                return next as i64;
            }
            // Past a first byte the literal may now be too far ahead.
            position = next;
        }
    }

    /// Where the search starts its next thread, at byte `at` or later, or -1
    /// for nowhere. While threads are `alive` it cannot jump over them.
    fn start_from(&mut self, at: usize, alive: bool) -> i64 {
        if !alive {
            return self.next_start(at);
        }
        let filter = &self.re.filter;
        if let Some(firsts) = filter.firsts {
            if at >= self.vm.size {
                return -1;
            }
            let byte = self.text[at];
            if (firsts[(byte >> 6) as usize] >> (byte & 63)) & 1 == 0 {
                return -1;
            }
        }
        // A literal with no bound on its place is tested only where the
        // search jumps.
        if filter.hi >= 0 && !filter.literal.is_empty() && !self.literal_near(at) {
            return -1;
        }
        at as i64
    }

    /// Whether the prefilter's literal is close enough after byte `at` for a
    /// match to start there. Each literal found marks the bytes it is close
    /// enough to, so most calls need no search.
    fn literal_near(&mut self, at: usize) -> bool {
        let vm = &mut *self.vm;
        let filter = &self.re.filter;
        if at as i64 >= vm.near_from && at as i64 <= vm.near_until {
            return true;
        }
        let want = at + filter.lo;
        if want + filter.literal.len() > vm.size {
            return false;
        }
        if vm.hit_from > want || (vm.hit >= 0 && (vm.hit as usize) < want) {
            vm.hit_from = want;
            let program = &self.re.program;
            vm.hit = find_literal(
                self.text,
                &filter.literal,
                program.rare1,
                program.rare2,
                want,
            )
            .map_or(-1, |found| found as i64);
            if vm.hit >= 0 {
                if filter.hi < 0 {
                    vm.near_from = at as i64;
                    vm.near_until = vm.size as i64;
                } else {
                    vm.near_from = vm.hit - filter.hi;
                    vm.near_until = vm.hit - filter.lo as i64;
                }
            }
        }
        vm.hit >= 0 && (filter.hi < 0 || vm.hit as usize <= at + filter.hi as usize)
    }

    // -- Series --

    /// Runs the next search of a series and leaves the match in `found`:
    /// after a match the next search starts at its end, or one character
    /// later when it is empty, and an empty match where the last one ended
    /// is dropped. False when no match is left.
    fn advance(&mut self) -> bool {
        while !self.vm.finished {
            if !self.locate(self.vm.from) {
                self.vm.finished = true;
                return false;
            }
            let start = self.vm.found[0] as usize;
            let end = self.vm.found[1] as usize;
            if start != end {
                self.vm.from = end;
                self.vm.last_end = end as i64;
                return true;
            }
            let repeated = self.vm.last_end == start as i64;
            self.vm.last_end = end as i64;
            if end == self.vm.size {
                self.vm.finished = true;
            } else {
                self.vm.from = end + scalar_width(self.text[end]);
            }
            if !repeated {
                return true;
            }
        }
        false
    }

    /// The next match at byte `from` or later, its slots in `found`. A call
    /// that wants groups on a short text runs the backtracker alone, as Go's
    /// regexp does; otherwise the DFAs find the match's bounds, and a call
    /// that wants groups gets them by backtracking over just those bounds.
    fn locate(&mut self, from: usize) -> bool {
        let width = self.program().ops.len();
        if self.vm.slot_count > 2 && width * (self.vm.size - from + 1) <= MAX_VISITED {
            return self.backtrack(from, self.vm.size, false);
        }
        if self.program().contextual {
            return self.run(from, false, -1);
        }
        if !self.search(from, false) {
            return false;
        }
        if self.vm.slot_count > 2 {
            let (start, end) = (self.vm.found[0] as usize, self.vm.found[1] as usize);
            self.backtrack(start, end, true);
        }
        true
    }

    /// One search from byte `from`: with `earliest`, whether any match is
    /// there; otherwise the leftmost-first match's bounds, put in `found`.
    /// The forward DFA finds the end and the reverse DFA the start, and the
    /// Pike VM runs the search when either one's cache gives out.
    fn search(&mut self, from: usize, earliest: bool) -> bool {
        if self.program().contextual {
            return self.run(from, earliest, -1);
        }
        if self.program().anchored && from > 0 {
            return false;
        }
        let end = self.forward_end(from, earliest);
        if end == -2 {
            return self.run(from, earliest, -1);
        }
        if end < 0 {
            return false;
        }
        if earliest {
            return true;
        }
        let mut start = from as i64;
        // Every match of an anchored pattern starts at byte 0, `from`.
        if end as usize > from && !self.program().anchored {
            start = self.reverse_start(from, end as usize);
            if start < 0 {
                return self.run(from, earliest, -1);
            }
        }
        self.vm.found[0] = start;
        self.vm.found[1] = end;
        true
    }

    // -- Lazy DFA searches --

    /// The end of the leftmost-first match that starts at byte `from` or
    /// later, -1 when there is none, or -2 when the cache gave out; with
    /// `earliest`, the end of the first match seen. Each byte costs one
    /// table read until a special state.
    fn forward_end(&mut self, from: usize, earliest: bool) -> i64 {
        let re = self.re;
        let mut dfa = re.forward.borrow_mut();
        dfa.cleared = false;
        let text = self.text;
        let size = self.vm.size;
        let mut at = from;
        if self.vm.filtered {
            let first = self.next_start(from);
            if first < 0 {
                return -1;
            }
            at = first as usize;
        }
        let mut code = dfa.start_code(if at == 0 { 0 } else { 1 });
        let stride = dfa.stride;
        let mut found: i64 = -1;
        while code != UNKNOWN {
            let mut row = code as usize;
            if code >= SPECIAL {
                row = (code - SPECIAL) as usize;
                let flag = dfa.cache.flags[row / stride];
                if flag & DEAD != 0 {
                    return found;
                }
                if flag & MATCH != 0 {
                    found = at as i64;
                    if earliest {
                        return found;
                    }
                } else if flag & TAGGED_START != 0 {
                    // A start state with no thread older than itself:
                    // nothing is lost by moving on to where the literal
                    // allows a match.
                    let skip = self.next_start(at);
                    if skip < 0 {
                        return found;
                    }
                    at = at.max(skip as usize);
                }
            }
            {
                let trans = &dfa.cache.trans;
                let classes = &dfa.classes;
                while at < size {
                    let next = trans[row + classes[text[at] as usize] as usize];
                    if next >= SPECIAL {
                        break;
                    }
                    row = next as usize;
                    at += 1;
                }
            }
            if at >= size {
                if found != size as i64 && dfa.ends_matching(row / stride, size == 0, true) {
                    found = size as i64;
                }
                return found;
            }
            let class = dfa.classes[text[at] as usize] as usize;
            code = dfa.cache.trans[row + class];
            if code == UNKNOWN {
                code = dfa.transition(row / stride, class);
            }
            at += 1;
        }
        -2
    }

    /// The start of the match that ends at byte `end`, scanning back to
    /// `from`: the reverse DFA keeps every thread, so the last match it sees
    /// is the leftmost start. -1 when the cache gave out.
    fn reverse_start(&mut self, from: usize, end: usize) -> i64 {
        let mut dfa = self.re.reverse.borrow_mut();
        dfa.cleared = false;
        let text = self.text;
        let size = self.vm.size;
        let mut code = dfa.start_code(if end == size { 0 } else { 1 });
        let stride = dfa.stride;
        let mut found: i64 = -1;
        let mut at = end;
        while code != UNKNOWN {
            let mut row = code as usize;
            if code >= SPECIAL {
                row = (code - SPECIAL) as usize;
                let flag = dfa.cache.flags[row / stride];
                if flag & DEAD != 0 {
                    return found;
                }
                if flag & MATCH != 0 {
                    found = at as i64;
                }
            }
            {
                let trans = &dfa.cache.trans;
                let classes = &dfa.classes;
                while at > from {
                    let next = trans[row + classes[text[at - 1] as usize] as usize];
                    if next >= SPECIAL {
                        break;
                    }
                    row = next as usize;
                    at -= 1;
                }
            }
            if at <= from {
                if found != from as i64 && dfa.ends_matching(row / stride, from == 0, from == size)
                {
                    found = from as i64;
                }
                return found;
            }
            let class = dfa.classes[text[at - 1] as usize] as usize;
            code = dfa.cache.trans[row + class];
            if code == UNKNOWN {
                code = dfa.transition(row / stride, class);
            }
            at -= 1;
        }
        -1
    }

    // -- Pike VM --

    fn take_row(&mut self) -> usize {
        self.vm.spare -= 1;
        self.vm.free[self.vm.spare]
    }

    fn give_row(&mut self, row: usize) {
        self.vm.free[self.vm.spare] = row;
        self.vm.spare += 1;
    }

    /// Adds a thread that starts at byte `at`, its slots in a row of its
    /// own, to the list at `side`, which holds `count` threads, and returns
    /// the list's new length.
    fn start_thread(&mut self, side: usize, count: usize, at: usize) -> usize {
        let row = self.take_row();
        let slot_count = self.vm.slot_count;
        let base = row * slot_count;
        for slot in 0..slot_count {
            self.vm.slots[base + slot] = if slot == 0 { at as i64 } else { -1 };
        }
        let length = self.add_thread(side, count, 0, at, row);
        if !self.vm.kept {
            self.give_row(row);
        }
        length
    }

    /// Adds the thread at `start`, with the slots in row `row`, to the list
    /// at `side`, following jumps, splits, saves, and assertions in priority
    /// order at byte `at`, and returns the list's new length. A thread the
    /// walk adds while a split still waits on the stack gets a copy of
    /// `row`; the last one takes `row` itself, with `kept` set.
    fn add_thread(
        &mut self,
        side: usize,
        count: usize,
        start: usize,
        at: usize,
        row: usize,
    ) -> usize {
        let re = self.re;
        let program = &re.program;
        let ops = &program.ops;
        let text = self.text;
        let vm = &mut *self.vm;
        let slot_count = vm.slot_count;
        let base = row * slot_count;
        let stamp = vm.stamp;
        let size = vm.size;
        vm.kept = false;
        // The byte the threads added step on next, 256 at the end.
        let byte = next_byte(text, at);
        let mut length = count;
        vm.stack[0] = start as i64;
        let mut top = 1;
        let mut splits = 1usize;
        while top > 0 {
            top -= 1;
            let entry = vm.stack[top];
            if entry < 0 {
                vm.slots[base + (-1 - entry) as usize] = vm.values[top];
                continue;
            }
            splits -= 1;
            // Follow the first choice in place; the stack holds only the
            // second choices and the slots to put back.
            let mut pc = entry as usize;
            loop {
                if vm.seen[pc] == stamp {
                    break;
                }
                vm.seen[pc] = stamp;
                let op = ops[pc];
                if op <= DONE {
                    vm.dense[side + length] = pc;
                    length += 1;
                    if splits == 0 {
                        vm.rows[side + pc] = row;
                        vm.kept = true;
                        return length;
                    }
                    vm.spare -= 1;
                    let copy = vm.free[vm.spare];
                    vm.rows[side + pc] = copy;
                    vm.slots
                        .copy_within(base..base + slot_count, copy * slot_count);
                    break;
                }
                match op {
                    SPLIT => {
                        // A branch whose lookahead lacks the next byte would
                        // fail on it: no thread for it, and no copy.
                        let go_left = may_step(program, program.left[pc], byte);
                        if may_step(program, program.right[pc], byte) {
                            if !go_left {
                                pc = program.right[pc];
                                continue;
                            }
                            vm.stack[top] = program.right[pc] as i64;
                            top += 1;
                            splits += 1;
                        } else if !go_left {
                            break;
                        }
                        pc = program.left[pc];
                    }
                    JUMP => pc = program.left[pc],
                    SAVE => {
                        let slot = program.left[pc];
                        if slot < slot_count {
                            vm.stack[top] = -1 - slot as i64;
                            vm.values[top] = vm.slots[base + slot];
                            top += 1;
                            vm.slots[base + slot] = at as i64;
                        }
                        pc += 1;
                    }
                    BEGIN => {
                        if at != 0 {
                            break;
                        }
                        pc += 1;
                    }
                    END => {
                        if at != size {
                            break;
                        }
                        pc += 1;
                    }
                    _ => {
                        if !assertion(program.points[pc], text, at) {
                            break;
                        }
                        pc += 1;
                    }
                }
            }
        }
        length
    }

    /// The Pike VM: threads in priority order, at most one per instruction at
    /// each position, starting at byte `from`. With `earliest`, true as soon
    /// as any thread reaches `Done`. With an `end` of 0 or more, the match is
    /// known to start at `from` and end at `end`.
    fn run(&mut self, from: usize, earliest: bool, end: i64) -> bool {
        let re = self.re;
        let program = &re.program;
        let ops = &program.ops;
        let text = self.text;
        let size = self.vm.size;
        let slot_count = self.vm.slot_count;
        let done = ops.len() - 1;
        if program.anchored && from > 0 {
            return false;
        }
        let anchored = program.anchored || end >= 0;
        let filtered = self.vm.filtered && end < 0;
        let mut current = 0;
        let mut next = ops.len();
        let mut at = from;
        if filtered {
            let start = self.next_start(from);
            if start < 0 {
                return false;
            }
            at = start as usize;
        }
        // Every row is free.
        let rows = 2 * ops.len() + 1;
        for (index, row) in self.vm.free[..rows].iter_mut().enumerate() {
            *row = index;
        }
        self.vm.spare = rows;
        self.vm.stamp += 1;
        let mut count = self.start_thread(current, 0, at);
        if earliest && self.vm.seen[done] == self.vm.stamp {
            return true;
        }
        let mut matched = false;
        loop {
            let mut next_count = 0;
            self.vm.stamp += 1;
            let mut point: i32 = -1;
            let mut after = at;
            if at < size {
                let lead = text[at];
                if lead < 128 {
                    point = lead as i32;
                    after = at + 1;
                } else {
                    after = at + scalar_width(lead);
                    point = scalar_point(text, at, after, lead);
                }
            }
            let mut index = 0;
            while index < count {
                let pc = self.vm.dense[current + index];
                index += 1;
                let row = self.vm.rows[current + pc];
                let op = ops[pc];
                let step = match op {
                    CHAR => point == program.points[pc],
                    ANY => point >= 0 && point != 10,
                    DONE => {
                        // A finished thread cuts off every thread it outranks.
                        let base = row * slot_count;
                        let vm = &mut *self.vm;
                        vm.found[..slot_count].copy_from_slice(&vm.slots[base..base + slot_count]);
                        if slot_count > 1 {
                            vm.found[1] = at as i64;
                        }
                        matched = true;
                        self.give_row(row);
                        while index < count {
                            let other = self.vm.rows[current + self.vm.dense[current + index]];
                            self.give_row(other);
                            index += 1;
                        }
                        break;
                    }
                    _ if point >= 0 => reads(program, pc, point),
                    _ => false,
                };
                if !step {
                    self.give_row(row);
                    continue;
                }
                next_count = self.add_thread(next, next_count, program.steps[pc], after, row);
                if !self.vm.kept {
                    self.give_row(row);
                }
                if earliest && self.vm.seen[done] == self.vm.stamp {
                    return true;
                }
            }
            if at >= size || at as i64 == end {
                break;
            }
            at = after;
            if !matched && !anchored {
                let seed = if filtered {
                    self.start_from(at, next_count > 0)
                } else {
                    at as i64
                };
                if seed >= 0 {
                    at = seed as usize;
                    next_count = self.start_thread(next, next_count, at);
                    if earliest && self.vm.seen[done] == self.vm.stamp {
                        return true;
                    }
                } else if next_count == 0 {
                    break;
                }
            } else if next_count == 0 {
                break;
            }
            std::mem::swap(&mut current, &mut next);
            count = next_count;
        }
        matched
    }

    // -- Bounded backtracker --

    /// Zeroes the backtracker's visited words from `clean` on, so that they
    /// hold the bits of the bytes from `base` to 4 past `at`, for a span
    /// ending at `end` and `width` bits a byte. Returns the first byte a
    /// step reads only after zeroing more. It zeroes at least twice the
    /// words zeroed before, never more than the span takes.
    fn zero_visited(&mut self, at: usize, base: usize, end: usize, width: usize) -> usize {
        let vm = &mut *self.vm;
        let ready = vm.clean;
        let span = end - base + 1;
        let bytes = (at - base + 5).min(span);
        let most = (span * width).div_ceil(64);
        let need = (bytes * width).div_ceil(64);
        let words = (2 * ready).min(most).max(need);
        let reused = words.min(vm.visited.len());
        if ready < reused {
            vm.visited[ready..reused].fill(0);
        }
        if vm.visited.len() < words {
            vm.visited.resize(words, 0);
        }
        vm.clean = words;
        let covered = base + words * 64 / width;
        if covered > end {
            return end;
        }
        if covered < base + 4 {
            base
        } else {
            covered - 4
        }
    }

    /// The groups of the next match from byte `from`, into `found`, found by
    /// a bounded backtracker (Go's regexp/backtrack.go, regex-automata's
    /// BoundedBacktracker). With `exact` the match is known to start at
    /// `from` and end at `end`; otherwise it starts at the first byte at or
    /// after `from` where the prefilter allows and a match starts. It tries
    /// the threads depth first in priority order, and each marked
    /// instruction at each byte at most once. A `Save` puts the old value on
    /// the trail and takes it back when the thread fails.
    fn backtrack(&mut self, from: usize, end: usize, exact: bool) -> bool {
        let re = self.re;
        let program = &re.program;
        let ops = &program.ops;
        if program.marked * (end - from + 1) > MAX_VISITED {
            return self.run(from, false, if exact { end as i64 } else { -1 });
        }
        if !exact && program.anchored && from > 0 {
            return false;
        }
        // The visited set starts at the first byte a match may start at.
        let mut start = from;
        if self.vm.filtered && !exact {
            let first = self.next_start(from);
            if first < 0 {
                return false;
            }
            start = first as usize;
        }
        let base = start;
        let marks = &program.marks;
        let width = program.marked;
        let ascii = &program.ascii;
        // A trail entry of `runs` or more holds a greedy loop's exits.
        let runs = ops.len();
        let text = self.text;
        let size = self.vm.size;
        let slot_count = self.vm.slot_count;
        // The visited bits are byte-major, and the first `clean` words,
        // zeroed by this search, hold those of every byte up to 4 past
        // `stop`, a scalar's widest step.
        let most = ((end - base + 1) * width).div_ceil(64);
        let first = FIRST_VISITED.min(most);
        if self.vm.visited.len() < first {
            self.vm.visited.resize(first, 0);
        }
        self.vm.visited[..first].fill(0);
        self.vm.clean = first;
        let mut stop = end;
        if first < most {
            let covered = base + first * 64 / width;
            stop = if covered < base + 4 {
                base
            } else {
                covered - 4
            };
        }
        loop {
            if self.vm.filtered && !exact && start > base {
                let next = self.next_start(start);
                if next < 0 {
                    return false;
                }
                start = next as usize;
            }
            if start >= stop {
                stop = self.zero_visited(start, base, end, width);
            }
            {
                let vm = &mut *self.vm;
                if slot_count > 0 {
                    vm.scratch[0] = start as i64;
                    vm.scratch[1..slot_count].fill(-1);
                }
                if vm.trail.len() < 2 {
                    vm.trail.resize(2, 0);
                }
                vm.trail[0] = 0;
                vm.trail[1] = start as i64;
            }
            let mut top = 2;
            while top > 0 {
                top -= 2;
                let entry = self.vm.trail[top];
                let value = self.vm.trail[top + 1];
                if entry < 0 {
                    self.vm.scratch[(-1 - entry) as usize] = value;
                    continue;
                }
                let mut pc = entry as usize;
                let mut at = value as usize;
                if pc >= runs {
                    // The exits of a greedy loop's run, from byte `first` up
                    // to `last`, held in one entry. The latest whose
                    // lookahead has the next byte comes off; the rest stay.
                    pc -= runs;
                    let first = (value >> 32) as usize;
                    at = (value & 0xffff_ffff) as usize;
                    let mut open;
                    loop {
                        while at < size && continuation(text[at]) {
                            at -= 1;
                        }
                        open = may_step(program, pc, next_byte(text, at));
                        if open || at == first {
                            break;
                        }
                        at -= 1;
                    }
                    if !open {
                        continue;
                    }
                    if at > first {
                        self.vm.trail[top + 1] = ((first as i64) << 32) | (at as i64 - 1);
                        top += 2;
                    }
                }
                'thread: loop {
                    let mark = marks[pc];
                    if mark >= 0 {
                        let key = (at - base) * width + mark as usize;
                        let bit = 1u64 << (key % 64);
                        let seen = self.vm.visited[key / 64];
                        if seen & bit != 0 {
                            break;
                        }
                        self.vm.visited[key / 64] = seen | bit;
                    }
                    let op = ops[pc];
                    if op <= NOT_CLASS {
                        if at >= stop {
                            if at >= end {
                                break;
                            }
                            stop = self.zero_visited(at, base, end, width);
                        }
                        let lead = text[at];
                        let mut after = at + 1;
                        if lead < 128 {
                            if (ascii[2 * pc + (lead >> 6) as usize] >> (lead & 63)) & 1 == 0 {
                                break;
                            }
                        } else {
                            after = at + scalar_width(lead);
                            if !reads(program, pc, scalar_point(text, at, after, lead)) {
                                break;
                            }
                        }
                        pc = program.steps[pc];
                        at = after;
                    } else if op == DONE {
                        let vm = &mut *self.vm;
                        vm.found[..slot_count].copy_from_slice(&vm.scratch[..slot_count]);
                        if slot_count > 1 {
                            vm.found[1] = at as i64;
                        }
                        return true;
                    } else if op == SPLIT {
                        let body = program.left[pc];
                        let out = program.right[pc];
                        let mut first: i64 = -1;
                        if ops[body] <= NOT_CLASS && program.steps[body] == pc {
                            // A greedy loop whose body is one instruction
                            // that reads a character, as `[0-9]+` and `.*`
                            // compile: the body steps from byte to byte here,
                            // and one trail entry holds the loop's exits from
                            // the bytes it passed.
                            let body_mark = marks[body];
                            first = at as i64;
                            loop {
                                if body_mark >= 0 {
                                    let key = (at - base) * width + body_mark as usize;
                                    let bit = 1u64 << (key % 64);
                                    let seen = self.vm.visited[key / 64];
                                    if seen & bit != 0 {
                                        break;
                                    }
                                    self.vm.visited[key / 64] = seen | bit;
                                }
                                if at >= stop {
                                    if at >= end {
                                        break;
                                    }
                                    stop = self.zero_visited(at, base, end, width);
                                }
                                let lead = text[at];
                                let mut after = at + 1;
                                if lead < 128 {
                                    if (ascii[2 * body + (lead >> 6) as usize] >> (lead & 63)) & 1
                                        == 0
                                    {
                                        break;
                                    }
                                } else {
                                    after = at + scalar_width(lead);
                                    if !reads(program, body, scalar_point(text, at, after, lead)) {
                                        break;
                                    }
                                }
                                if mark >= 0 {
                                    let key = (after - base) * width + mark as usize;
                                    let bit = 1u64 << (key % 64);
                                    let seen = self.vm.visited[key / 64];
                                    if seen & bit != 0 {
                                        break;
                                    }
                                    self.vm.visited[key / 64] = seen | bit;
                                }
                                at = after;
                            }
                        } else if !may_step(program, out, next_byte(text, at)) {
                            // A second choice whose lookahead lacks the next
                            // byte would fail on it: not kept to try later.
                            pc = body;
                            continue 'thread;
                        }
                        let vm = &mut *self.vm;
                        if top + 2 > vm.trail.len() {
                            vm.trail.resize(top + 2, 0);
                        }
                        if first < 0 {
                            vm.trail[top] = out as i64;
                            vm.trail[top + 1] = at as i64;
                        } else {
                            vm.trail[top] = (out + runs) as i64;
                            vm.trail[top + 1] = (first << 32) | at as i64;
                        }
                        top += 2;
                        if first >= 0 {
                            break;
                        }
                        pc = body;
                    } else if op == JUMP {
                        pc = program.left[pc];
                    } else if op == SAVE {
                        let slot = program.left[pc];
                        if slot < slot_count {
                            let vm = &mut *self.vm;
                            if top + 2 > vm.trail.len() {
                                vm.trail.resize(top + 2, 0);
                            }
                            vm.trail[top] = -1 - slot as i64;
                            vm.trail[top + 1] = vm.scratch[slot];
                            top += 2;
                            vm.scratch[slot] = at as i64;
                        }
                        pc += 1;
                    } else if op == BEGIN {
                        if at != 0 {
                            break;
                        }
                        pc += 1;
                    } else if op == END {
                        if at != size {
                            break;
                        }
                        pc += 1;
                    } else {
                        if !assertion(program.points[pc], text, at) {
                            break;
                        }
                        pc += 1;
                    }
                }
            }
            // A pair visited from an earlier start failed and fails again
            // from this one, so the visited set carries over.
            if exact || program.anchored || start >= end {
                return false;
            }
            start += scalar_width(text[start]);
        }
    }
}

// ---- Public surface ----------------------------------------------------------

/// A compiled regular expression: every match runs in time linear in the
/// text.
pub struct Regex {
    program: Program,
    filter: Prefilter,
    names: Vec<String>,
    forward: RefCell<Dfa>,
    reverse: RefCell<Dfa>,
    /// The VM a call takes and gives back; a call while it is taken gets a
    /// new one.
    idle: Cell<Option<Box<Vm>>>,
}

/// One match of a regex in a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match<'t> {
    pub start: usize,
    pub end: usize,
    pub text: &'t str,
}

/// The capture groups of one match: group 0 is the whole match.
pub struct Captures<'t> {
    text: &'t str,
    slots: Vec<i64>,
}

impl<'t> Captures<'t> {
    /// The match of group `index`, or `None` when it took no part.
    pub fn get(&self, index: usize) -> Option<Match<'t>> {
        let start = *self.slots.get(2 * index)?;
        let end = self.slots[2 * index + 1];
        if start < 0 || end < 0 {
            return None;
        }
        let (start, end) = (start as usize, end as usize);
        Some(Match {
            start,
            end,
            text: &self.text[start..end],
        })
    }
}

impl Regex {
    /// Compiles `pattern`, or returns the first error it holds.
    pub fn new(pattern: &str) -> Result<Regex, RegexError> {
        let source = Pattern::of(pattern);
        let mut names = vec![String::new()];
        let mut flags = 0;
        let parsed = parse_alternation(&source, 0, &mut names, &mut flags)?;
        if parsed.next < source.chars.len() {
            return Err(RegexError::UnmatchedParen(source.offset(parsed.next)));
        }
        if program_size(&parsed.node) > MAX_PROGRAM {
            return Err(RegexError::TooLarge(0));
        }
        let mut instructions = Vec::new();
        compile(&parsed.node, &mut instructions);
        instructions.push(Inst::Done);
        let filter = prefilter(&parsed.node);
        let mut program = lower(instructions);
        (program.rare1, program.rare2) = rare_pair(&filter.literal);
        let Automaton {
            forward,
            reverse,
            nodes,
            classes,
            reps,
        } = automaton(&program);
        let done = program.ops.len() - 1;
        let tagged = !filter.literal.is_empty();
        let forward = Dfa::new(forward, classes, &reps, nodes, done, true, tagged);
        let reverse = Dfa::new(reverse, classes, &reps, done, 0, false, false);
        let idle = Box::new(Vm::blank(&program, &filter));
        Ok(Regex {
            program,
            filter,
            names,
            forward: RefCell::new(forward),
            reverse: RefCell::new(reverse),
            idle: Cell::new(Some(idle)),
        })
    }

    /// Two slots per group, group 0 included.
    fn slot_count(&self) -> usize {
        2 * self.names.len()
    }

    /// Where the literal every match holds first appears in `text`, -1 when
    /// it does not, so that nothing can match, and 0 when there is none.
    /// A text without the literal costs one scan and no search.
    fn first_literal(&self, text: &[u8]) -> i64 {
        let filter = &self.filter;
        if self.program.anchored {
            // Every match is nonempty and starts at byte 0 with one of
            // `firsts`, when there are any.
            if let (Some(firsts), Some(&lead)) = (filter.firsts, text.first())
                && (firsts[(lead >> 6) as usize] >> (lead & 63)) & 1 == 0
            {
                return -1;
            }
        }
        let width = filter.literal.len();
        if width == 0 {
            return 0;
        }
        let (rare1, rare2) = (self.program.rare1, self.program.rare2);
        if self.program.anchored && filter.hi >= 0 {
            let end = filter.hi as usize + width;
            if end < text.len() {
                return find_literal(&text[..end], &filter.literal, rare1, rare2, filter.lo)
                    .map_or(-1, |found| found as i64);
            }
        }
        find_literal(text, &filter.literal, rare1, rare2, 0).map_or(-1, |found| found as i64)
    }

    /// The VM for one call on `text`, readied for it.
    fn take(&self, text: &[u8], slot_count: usize, first: i64) -> Box<Vm> {
        let mut vm = self
            .idle
            .take()
            .unwrap_or_else(|| Box::new(Vm::blank(&self.program, &self.filter)));
        vm.ready(self.program.ops.len(), text.len(), slot_count, first);
        vm
    }

    fn give(&self, vm: Box<Vm>) {
        self.idle.set(Some(vm));
    }

    /// True when the regex matches anywhere in `text`. The forward DFA stops
    /// at the first match state.
    pub fn is_match(&self, text: &str) -> bool {
        let bytes = text.as_bytes();
        let first = self.first_literal(bytes);
        if first < 0 {
            return false;
        }
        let mut vm = self.take(bytes, 0, first);
        let found = Search {
            re: self,
            vm: &mut vm,
            text: bytes,
        }
        .search(0, true);
        self.give(vm);
        found
    }

    /// The capture groups of the leftmost match, or `None`.
    pub fn captures<'t>(&self, text: &'t str) -> Option<Captures<'t>> {
        let bytes = text.as_bytes();
        let first = self.first_literal(bytes);
        if first < 0 {
            return None;
        }
        let mut vm = self.take(bytes, self.slot_count(), first);
        let found = Search {
            re: self,
            vm: &mut vm,
            text: bytes,
        }
        .locate(0);
        let groups = found.then(|| Captures {
            text,
            slots: vm.found.clone(),
        });
        self.give(vm);
        groups
    }

    /// Every non-overlapping match in `text`, from left to right.
    pub fn find_iter<'r, 't>(&'r self, text: &'t str) -> Matches<'r, 't> {
        Matches {
            re: self,
            text,
            vm: None,
            finished: false,
        }
    }

    /// The text with every non-overlapping match replaced. A replacement
    /// with no `$` is copied as it is, and the search needs no groups;
    /// otherwise `$n`, `${n}`, `${name}` and `$$` expand.
    pub fn replace_all(&self, text: &str, replacement: &str) -> String {
        let bytes = text.as_bytes();
        let first = self.first_literal(bytes);
        if first < 0 {
            return text.to_owned();
        }
        let literal = !replacement.contains('$');
        let width = if literal { 2 } else { self.slot_count() };
        let mut vm = self.take(bytes, width, first);
        let mut search = Search {
            re: self,
            vm: &mut vm,
            text: bytes,
        };
        let mut found = search.advance();
        if !found {
            self.give(vm);
            return text.to_owned();
        }
        let mut output = String::with_capacity(text.len());
        let mut last = 0;
        while found {
            let start = search.vm.found[0] as usize;
            output.push_str(&text[last..start]);
            if literal {
                output.push_str(replacement);
            } else {
                let groups = Captures {
                    text,
                    slots: search.vm.found.clone(),
                };
                self.expand_append(replacement, &groups, &mut output);
            }
            last = search.vm.found[1] as usize;
            found = search.advance();
        }
        output.push_str(&text[last..]);
        self.give(vm);
        output
    }

    fn expand_append(&self, template: &str, groups: &Captures, output: &mut String) {
        let bytes = template.as_bytes();
        let size = bytes.len();
        let digits = |start: usize, end: usize| {
            let mut value = Some(0usize);
            let mut at = start;
            while at < end && bytes[at].is_ascii_digit() {
                value = value
                    .and_then(|v| v.checked_mul(10))
                    .and_then(|v| v.checked_add((bytes[at] - b'0') as usize));
                at += 1;
            }
            (value, at)
        };
        let group_text = |found: Option<Match>| found.map_or("", |m| m.text).to_owned();
        let mut literal = 0;
        let mut at = 0;
        // `closing` advances monotonically to the next closing brace.
        let mut closing = 0;
        while at < size {
            if bytes[at] != b'$' || at + 1 >= size {
                at += 1;
                continue;
            }
            let reference: Option<(String, usize)> = if bytes[at + 1] == b'$' {
                Some(("$".to_owned(), at + 2))
            } else if bytes[at + 1] == b'{' {
                closing = closing.max(at + 2);
                while closing < size && bytes[closing] != b'}' {
                    closing += 1;
                }
                let end = closing;
                if end >= size {
                    None
                } else {
                    let (value, next) = digits(at + 2, end);
                    let name = &template[at + 2..end];
                    if next == end && end > at + 2 {
                        Some((
                            value.map_or(String::new(), |v| group_text(groups.get(v))),
                            end + 1,
                        ))
                    } else if !name.is_empty()
                        && !name.as_bytes()[0].is_ascii_digit()
                        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    {
                        let index = self.names.iter().skip(1).position(|n| n == name);
                        Some((
                            index.map_or(String::new(), |i| group_text(groups.get(i + 1))),
                            end + 1,
                        ))
                    } else {
                        None
                    }
                }
            } else {
                let (value, next) = digits(at + 1, size);
                (next > at + 1).then(|| {
                    (
                        value.map_or(String::new(), |v| group_text(groups.get(v))),
                        next,
                    )
                })
            };
            match reference {
                None => at += 1,
                Some((text, next)) => {
                    output.push_str(&template[literal..at]);
                    output.push_str(&text);
                    at = next;
                    literal = at;
                }
            }
        }
        output.push_str(&template[literal..]);
    }
}

/// A lazy cursor over non-overlapping matches, in source order. It holds
/// the regex's VM from its first search until it is done or dropped.
pub struct Matches<'r, 't> {
    re: &'r Regex,
    text: &'t str,
    vm: Option<Box<Vm>>,
    finished: bool,
}

impl<'t> Iterator for Matches<'_, 't> {
    type Item = Match<'t>;

    fn next(&mut self) -> Option<Match<'t>> {
        if self.finished {
            return None;
        }
        let bytes = self.text.as_bytes();
        if self.vm.is_none() {
            let first = self.re.first_literal(bytes);
            if first < 0 {
                self.finished = true;
                return None;
            }
            self.vm = Some(self.re.take(bytes, 2, first));
        }
        let vm = self.vm.as_mut().expect("a VM");
        let found = Search {
            re: self.re,
            vm,
            text: bytes,
        }
        .advance();
        if !found {
            self.finished = true;
            if let Some(vm) = self.vm.take() {
                self.re.give(vm);
            }
            return None;
        }
        let (start, end) = (vm.found[0] as usize, vm.found[1] as usize);
        Some(Match {
            start,
            end,
            text: &self.text[start..end],
        })
    }
}

impl Drop for Matches<'_, '_> {
    fn drop(&mut self) {
        if let Some(vm) = self.vm.take() {
            self.re.give(vm);
        }
    }
}
