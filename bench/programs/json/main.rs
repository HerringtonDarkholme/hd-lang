// json: encode records to JSON text, decode them back, check the sums.
//
// Ported from main.hd. Std only, so the program carries its own codec in the
// shape of hd's std.encoding.json and of serde_json: `Serialize` writes a
// value straight into the output text, and `Deserialize` reads it in one
// pass from a byte cursor, taking an object's keys in any order. The two
// `Record` impls are what a derive generates.

use std::fmt;

const N: usize = 170_000;

struct Record {
    id: i64,
    name: String,
    active: bool,
    score: i64,
    tags: Vec<String>,
}

#[derive(Debug)]
enum Error {
    Syntax(usize, &'static str),
    MissingField(&'static str),
    DuplicateField(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Syntax(at, what) => write!(f, "{what} at byte {at}"),
            Error::MissingField(name) => write!(f, "missing field `{name}`"),
            Error::DuplicateField(name) => write!(f, "duplicate field `{name}`"),
        }
    }
}

// ---- Encoding ------------------------------------------------------------

trait Serialize {
    fn serialize(&self, out: &mut Vec<u8>);
}

impl Serialize for i64 {
    fn serialize(&self, out: &mut Vec<u8>) {
        // Digits from the end of a stack buffer, two at a time.
        const PAIRS: &[u8; 200] = b"0001020304050607080910111213141516171819\
            2021222324252627282930313233343536373839\
            4041424344454647484950515253545556575859\
            6061626364656667686970717273747576777879\
            8081828384858687888990919293949596979899";
        let mut buffer = [0u8; 20];
        let mut at = buffer.len();
        let mut n = self.unsigned_abs();
        while n >= 100 {
            let pair = (n % 100) as usize * 2;
            n /= 100;
            at -= 2;
            buffer[at..at + 2].copy_from_slice(&PAIRS[pair..pair + 2]);
        }
        if n >= 10 {
            let pair = n as usize * 2;
            at -= 2;
            buffer[at..at + 2].copy_from_slice(&PAIRS[pair..pair + 2]);
        } else {
            at -= 1;
            buffer[at] = b'0' + n as u8;
        }
        if *self < 0 {
            out.push(b'-');
        }
        out.extend_from_slice(&buffer[at..]);
    }
}

impl Serialize for bool {
    fn serialize(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(if *self { b"true" } else { b"false" });
    }
}

impl Serialize for str {
    fn serialize(&self, out: &mut Vec<u8>) {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let bytes = self.as_bytes();
        out.push(b'"');
        // Copies each run of bytes that need no escape in one call.
        let mut start = 0;
        for (at, &byte) in bytes.iter().enumerate() {
            let escape: &[u8] = match byte {
                b'"' => b"\\\"",
                b'\\' => b"\\\\",
                b'\n' => b"\\n",
                b'\r' => b"\\r",
                b'\t' => b"\\t",
                0x08 => b"\\b",
                0x0c => b"\\f",
                0..=0x1f => &[
                    b'\\',
                    b'u',
                    b'0',
                    b'0',
                    HEX[(byte >> 4) as usize],
                    HEX[(byte & 15) as usize],
                ],
                _ => continue,
            };
            out.extend_from_slice(&bytes[start..at]);
            out.extend_from_slice(escape);
            start = at + 1;
        }
        out.extend_from_slice(&bytes[start..]);
        out.push(b'"');
    }
}

impl Serialize for String {
    fn serialize(&self, out: &mut Vec<u8>) {
        self.as_str().serialize(out);
    }
}

impl<T: Serialize> Serialize for Vec<T> {
    fn serialize(&self, out: &mut Vec<u8>) {
        out.push(b'[');
        for (i, item) in self.iter().enumerate() {
            if i > 0 {
                out.push(b',');
            }
            item.serialize(out);
        }
        out.push(b']');
    }
}

impl Serialize for Record {
    fn serialize(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(b"{\"id\":");
        self.id.serialize(out);
        out.extend_from_slice(b",\"name\":");
        self.name.serialize(out);
        out.extend_from_slice(b",\"active\":");
        self.active.serialize(out);
        out.extend_from_slice(b",\"score\":");
        self.score.serialize(out);
        out.extend_from_slice(b",\"tags\":");
        self.tags.serialize(out);
        out.push(b'}');
    }
}

fn encode<T: Serialize + ?Sized>(value: &T) -> String {
    let mut out = Vec::new();
    value.serialize(&mut out);
    // Every byte written is ASCII or comes from a `str`.
    String::from_utf8(out).expect("JSON text is UTF-8")
}

// ---- Decoding ------------------------------------------------------------

/// A one-pass reader over JSON text.
struct Reader<'a> {
    text: &'a str,
    bytes: &'a [u8],
    at: usize,
}

/// A decoded string: borrowed from the text when it holds no escape.
enum Text<'a> {
    Borrowed(&'a str),
    Owned(String),
}

impl Text<'_> {
    fn as_str(&self) -> &str {
        match self {
            Text::Borrowed(text) => text,
            Text::Owned(text) => text,
        }
    }

    fn into_string(self) -> String {
        match self {
            Text::Borrowed(text) => text.to_owned(),
            Text::Owned(text) => text,
        }
    }
}

impl<'a> Reader<'a> {
    fn new(text: &'a str) -> Self {
        Reader {
            text,
            bytes: text.as_bytes(),
            at: 0,
        }
    }

    fn error<T>(&self, what: &'static str) -> Result<T, Error> {
        Err(Error::Syntax(self.at, what))
    }

    #[inline]
    fn skip_whitespace(&mut self) {
        while let Some(b' ' | b'\n' | b'\r' | b'\t') = self.bytes.get(self.at) {
            self.at += 1;
        }
    }

    /// The next byte after whitespace, not consumed.
    #[inline]
    fn peek(&mut self) -> Option<u8> {
        self.skip_whitespace();
        self.bytes.get(self.at).copied()
    }

    #[inline]
    fn expect(&mut self, byte: u8, what: &'static str) -> Result<(), Error> {
        if self.peek() == Some(byte) {
            self.at += 1;
            Ok(())
        } else {
            self.error(what)
        }
    }

    fn literal(&mut self, word: &[u8]) -> Result<(), Error> {
        if self.bytes[self.at..].starts_with(word) {
            self.at += word.len();
            Ok(())
        } else {
            self.error("expected a literal")
        }
    }

    fn string(&mut self) -> Result<Text<'a>, Error> {
        self.expect(b'"', "expected a string")?;
        let start = self.at;
        // Fast path: a run with no escape and no control byte is borrowed.
        loop {
            match self.bytes.get(self.at) {
                Some(b'"') => {
                    let text = &self.text[start..self.at];
                    self.at += 1;
                    return Ok(Text::Borrowed(text));
                }
                Some(b'\\') => break,
                Some(0..=0x1f) => return self.error("control character in a string"),
                Some(_) => self.at += 1,
                None => return self.error("unterminated string"),
            }
        }
        let mut out = String::from(&self.text[start..self.at]);
        loop {
            let run = self.at;
            loop {
                match self.bytes.get(self.at) {
                    Some(b'"' | b'\\') => break,
                    Some(0..=0x1f) => return self.error("control character in a string"),
                    Some(_) => self.at += 1,
                    None => return self.error("unterminated string"),
                }
            }
            out.push_str(&self.text[run..self.at]);
            if self.bytes[self.at] == b'"' {
                self.at += 1;
                return Ok(Text::Owned(out));
            }
            self.at += 1;
            let escaped = match self.bytes.get(self.at) {
                Some(b'"') => '"',
                Some(b'\\') => '\\',
                Some(b'/') => '/',
                Some(b'b') => '\u{8}',
                Some(b'f') => '\u{c}',
                Some(b'n') => '\n',
                Some(b'r') => '\r',
                Some(b't') => '\t',
                Some(b'u') => {
                    self.at += 1;
                    let high = self.hex4()?;
                    let point = if (0xd800..0xdc00).contains(&high) {
                        if !self.bytes[self.at..].starts_with(b"\\u") {
                            return self.error("unpaired surrogate");
                        }
                        self.at += 2;
                        let low = self.hex4()?;
                        if !(0xdc00..0xe000).contains(&low) {
                            return self.error("unpaired surrogate");
                        }
                        0x10000 + ((high - 0xd800) << 10) + (low - 0xdc00)
                    } else {
                        high
                    };
                    match char::from_u32(point) {
                        Some(c) => out.push(c),
                        None => return self.error("unpaired surrogate"),
                    }
                    continue;
                }
                _ => return self.error("invalid escape"),
            };
            self.at += 1;
            out.push(escaped);
        }
    }

    fn hex4(&mut self) -> Result<u32, Error> {
        let mut value = 0;
        for _ in 0..4 {
            let digit = match self.bytes.get(self.at) {
                Some(&b @ b'0'..=b'9') => b - b'0',
                Some(&b @ b'a'..=b'f') => b - b'a' + 10,
                Some(&b @ b'A'..=b'F') => b - b'A' + 10,
                _ => return self.error("invalid \\u escape"),
            };
            value = value * 16 + digit as u32;
            self.at += 1;
        }
        Ok(value)
    }

    /// Skips one value of any kind, for a key the type does not have.
    fn skip_value(&mut self) -> Result<(), Error> {
        match self.peek() {
            Some(b'"') => self.string().map(drop),
            Some(b'{') => {
                self.at += 1;
                if self.peek() == Some(b'}') {
                    self.at += 1;
                    return Ok(());
                }
                loop {
                    self.string()?;
                    self.expect(b':', "expected ':'")?;
                    self.skip_value()?;
                    match self.peek() {
                        Some(b',') => self.at += 1,
                        Some(b'}') => {
                            self.at += 1;
                            return Ok(());
                        }
                        _ => return self.error("expected ',' or '}'"),
                    }
                }
            }
            Some(b'[') => {
                self.at += 1;
                if self.peek() == Some(b']') {
                    self.at += 1;
                    return Ok(());
                }
                loop {
                    self.skip_value()?;
                    match self.peek() {
                        Some(b',') => self.at += 1,
                        Some(b']') => {
                            self.at += 1;
                            return Ok(());
                        }
                        _ => return self.error("expected ',' or ']'"),
                    }
                }
            }
            Some(b't') => self.literal(b"true"),
            Some(b'f') => self.literal(b"false"),
            Some(b'n') => self.literal(b"null"),
            Some(b'-' | b'0'..=b'9') => self.number_text().map(drop),
            _ => self.error("expected a value"),
        }
    }

    /// The text of a JSON number, checked against the grammar.
    fn number_text(&mut self) -> Result<&'a str, Error> {
        self.skip_whitespace();
        let start = self.at;
        let digits = |reader: &mut Self| {
            let from = reader.at;
            while let Some(b'0'..=b'9') = reader.bytes.get(reader.at) {
                reader.at += 1;
            }
            reader.at > from
        };
        if self.bytes.get(self.at) == Some(&b'-') {
            self.at += 1;
        }
        if self.bytes.get(self.at) == Some(&b'0') {
            self.at += 1;
        } else if !digits(self) {
            return self.error("expected a number");
        }
        if self.bytes.get(self.at) == Some(&b'.') {
            self.at += 1;
            if !digits(self) {
                return self.error("expected a fraction");
            }
        }
        if let Some(b'e' | b'E') = self.bytes.get(self.at) {
            self.at += 1;
            if let Some(b'+' | b'-') = self.bytes.get(self.at) {
                self.at += 1;
            }
            if !digits(self) {
                return self.error("expected an exponent");
            }
        }
        Ok(&self.text[start..self.at])
    }

    /// Whether only whitespace is left.
    fn finish(&mut self) -> Result<(), Error> {
        match self.peek() {
            None => Ok(()),
            Some(_) => self.error("trailing characters"),
        }
    }
}

trait Deserialize: Sized {
    fn deserialize(reader: &mut Reader<'_>) -> Result<Self, Error>;
}

impl Deserialize for i64 {
    fn deserialize(reader: &mut Reader<'_>) -> Result<Self, Error> {
        reader.skip_whitespace();
        let start = reader.at;
        let negative = reader.bytes.get(reader.at) == Some(&b'-');
        if negative {
            reader.at += 1;
        }
        let digits = reader.at;
        // Accumulates negatively, so i64::MIN parses too.
        let mut value: i64 = 0;
        while let Some(&byte @ b'0'..=b'9') = reader.bytes.get(reader.at) {
            value = match value
                .checked_mul(10)
                .and_then(|v| v.checked_sub((byte - b'0') as i64))
            {
                Some(v) => v,
                None => return reader.error("integer out of range"),
            };
            reader.at += 1;
        }
        let count = reader.at - digits;
        if count == 0 || (count > 1 && reader.bytes[digits] == b'0') {
            reader.at = start;
            return reader.error("expected an integer");
        }
        if let Some(b'.' | b'e' | b'E') = reader.bytes.get(reader.at) {
            return reader.error("expected an integer");
        }
        if negative {
            Ok(value)
        } else {
            match value.checked_neg() {
                Some(v) => Ok(v),
                None => reader.error("integer out of range"),
            }
        }
    }
}

impl Deserialize for bool {
    fn deserialize(reader: &mut Reader<'_>) -> Result<Self, Error> {
        match reader.peek() {
            Some(b't') => reader.literal(b"true").map(|_| true),
            Some(b'f') => reader.literal(b"false").map(|_| false),
            _ => reader.error("expected a boolean"),
        }
    }
}

impl Deserialize for String {
    fn deserialize(reader: &mut Reader<'_>) -> Result<Self, Error> {
        reader.string().map(Text::into_string)
    }
}

impl<T: Deserialize> Deserialize for Vec<T> {
    fn deserialize(reader: &mut Reader<'_>) -> Result<Self, Error> {
        reader.expect(b'[', "expected an array")?;
        let mut items = Vec::new();
        if reader.peek() == Some(b']') {
            reader.at += 1;
            return Ok(items);
        }
        loop {
            items.push(T::deserialize(reader)?);
            match reader.peek() {
                Some(b',') => reader.at += 1,
                Some(b']') => {
                    reader.at += 1;
                    return Ok(items);
                }
                _ => return reader.error("expected ',' or ']'"),
            }
        }
    }
}

/// Reads a field once: a second occurrence of its key is an error.
fn field<T: Deserialize>(
    slot: &mut Option<T>,
    name: &'static str,
    reader: &mut Reader<'_>,
) -> Result<(), Error> {
    if slot.is_some() {
        return Err(Error::DuplicateField(name));
    }
    *slot = Some(T::deserialize(reader)?);
    Ok(())
}

impl Deserialize for Record {
    fn deserialize(reader: &mut Reader<'_>) -> Result<Self, Error> {
        reader.expect(b'{', "expected an object")?;
        let mut id = None;
        let mut name = None;
        let mut active = None;
        let mut score = None;
        let mut tags = None;
        if reader.peek() == Some(b'}') {
            reader.at += 1;
        } else {
            loop {
                let key = reader.string()?;
                reader.expect(b':', "expected ':'")?;
                match key.as_str() {
                    "id" => field(&mut id, "id", reader)?,
                    "name" => field(&mut name, "name", reader)?,
                    "active" => field(&mut active, "active", reader)?,
                    "score" => field(&mut score, "score", reader)?,
                    "tags" => field(&mut tags, "tags", reader)?,
                    _ => reader.skip_value()?,
                }
                match reader.peek() {
                    Some(b',') => reader.at += 1,
                    Some(b'}') => {
                        reader.at += 1;
                        break;
                    }
                    _ => return reader.error("expected ',' or '}'"),
                }
            }
        }
        Ok(Record {
            id: id.ok_or(Error::MissingField("id"))?,
            name: name.ok_or(Error::MissingField("name"))?,
            active: active.ok_or(Error::MissingField("active"))?,
            score: score.ok_or(Error::MissingField("score"))?,
            tags: tags.ok_or(Error::MissingField("tags"))?,
        })
    }
}

fn decode<T: Deserialize>(text: &str) -> Result<T, Error> {
    let mut reader = Reader::new(text);
    let value = T::deserialize(&mut reader)?;
    reader.finish()?;
    Ok(value)
}

fn main() {
    let records: Vec<Record> = (0..N)
        .map(|i| Record {
            id: i as i64,
            name: format!("user{i}"),
            active: i % 3 == 0,
            score: (i * 37 % 1000) as i64,
            tags: vec![format!("t{}", i % 10), format!("g{}", i % 7)],
        })
        .collect();
    let text = encode(&records);
    let back: Vec<Record> = match decode(&text) {
        Ok(list) => list,
        Err(e) => panic!("decode: {e}"),
    };
    let mut sum: i64 = 0;
    for r in &back {
        sum += r.score + r.tags[1].len() as i64 + if r.active { 1 } else { 0 };
    }
    println!("{} {sum}", text.len());
}
