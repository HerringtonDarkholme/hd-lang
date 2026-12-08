// Port of AWFY benchmarks/JavaScript/json.js and the used Vector methods in
// benchmarks/JavaScript/som.js, revision 715573ac44d59a449eea593ceb3709fcb6b0cbf1.
// Copyright (c) 2015-2016 Stefan Marr. MIT; full notice in LICENSE.
// Keeps the parser method structure, polymorphic values, 32-slot hash index,
// and explicit fixed-array Vector copying. Ownership follows AWFY's C++ rules:
// JSON trees own their children; literal nodes are allocated for uniformity.
#![allow(dead_code)] // Retain the published value interface, including unused queries.
use std::env;
const INPUT: &str = include_str!("input.json");

struct Vector<T> {
    storage: Vec<Option<T>>,
    first_idx: usize,
    last_idx: usize,
}
impl<T> Vector<T> {
    fn new() -> Self {
        Self {
            storage: Vec::new(),
            first_idx: 0,
            last_idx: 0,
        }
    }
    fn at(&self, index: usize) -> Option<&T> {
        self.storage.get(index).and_then(Option::as_ref)
    }
    fn append(&mut self, element: T) {
        if self.storage.is_empty() || self.last_idx >= self.storage.len() {
            let length = if self.storage.is_empty() {
                10
            } else {
                self.storage.len() * 2
            };
            let mut replacement: Vec<Option<T>> =
                std::iter::repeat_with(|| None).take(length).collect();
            let previous = std::mem::take(&mut self.storage);
            for (index, value) in previous.into_iter().enumerate() {
                replacement[index] = value;
            }
            self.storage = replacement;
        }
        self.storage[self.last_idx] = Some(element);
        self.last_idx += 1;
    }
    fn size(&self) -> usize {
        self.last_idx - self.first_idx
    }
    fn is_empty(&self) -> bool {
        self.last_idx == self.first_idx
    }
}
struct HashIndexTable {
    hash_table: [u8; 32],
}
impl HashIndexTable {
    fn new() -> Self {
        Self {
            hash_table: [0; 32],
        }
    }
    fn hash_slot_for(&self, name: &str) -> usize {
        name.len() * 1_402_589 & (self.hash_table.len() - 1)
    }
    fn add(&mut self, name: &str, index: usize) {
        let slot = self.hash_slot_for(name);
        self.hash_table[slot] = if index < 0xff { (index + 1) as u8 } else { 0 };
    }
    fn get(&self, name: &str) -> i32 {
        i32::from(self.hash_table[self.hash_slot_for(name)]) - 1
    }
}
trait JsonValue {
    fn is_object(&self) -> bool {
        false
    }
    fn is_array(&self) -> bool {
        false
    }
    fn is_number(&self) -> bool {
        false
    }
    fn is_string(&self) -> bool {
        false
    }
    fn is_boolean(&self) -> bool {
        false
    }
    fn is_true(&self) -> bool {
        false
    }
    fn is_false(&self) -> bool {
        false
    }
    fn is_null(&self) -> bool {
        false
    }
    fn as_object(&self) -> &JsonObject {
        panic!("Not an object")
    }
    fn as_array(&self) -> &JsonArray {
        panic!("Not an array")
    }
}
struct JsonArray {
    values: Vector<Box<dyn JsonValue>>,
}
impl JsonArray {
    fn new() -> Self {
        Self {
            values: Vector::new(),
        }
    }
    fn add(&mut self, value: Box<dyn JsonValue>) {
        self.values.append(value);
    }
    fn size(&self) -> usize {
        self.values.size()
    }
    fn get(&self, index: usize) -> Option<&dyn JsonValue> {
        self.values.at(index).map(|v| v.as_ref())
    }
}
impl JsonValue for JsonArray {
    fn is_array(&self) -> bool {
        true
    }
    fn as_array(&self) -> &JsonArray {
        self
    }
}
struct JsonLiteral {
    value: String,
    null: bool,
    true_value: bool,
    false_value: bool,
}
impl JsonLiteral {
    fn new(value: &str) -> Self {
        Self {
            value: value.into(),
            null: value == "null",
            true_value: value == "true",
            false_value: value == "false",
        }
    }
}
impl JsonValue for JsonLiteral {
    fn is_null(&self) -> bool {
        self.null
    }
    fn is_true(&self) -> bool {
        self.true_value
    }
    fn is_false(&self) -> bool {
        self.false_value
    }
    fn is_boolean(&self) -> bool {
        self.true_value || self.false_value
    }
}
struct JsonNumber {
    string: String,
}
impl JsonValue for JsonNumber {
    fn is_number(&self) -> bool {
        true
    }
}
struct JsonString {
    string: String,
}
impl JsonValue for JsonString {
    fn is_string(&self) -> bool {
        true
    }
}
struct JsonObject {
    names: Vector<String>,
    values: Vector<Box<dyn JsonValue>>,
    table: HashIndexTable,
}
impl JsonObject {
    fn new() -> Self {
        Self {
            names: Vector::new(),
            values: Vector::new(),
            table: HashIndexTable::new(),
        }
    }
    fn add(&mut self, name: String, value: Box<dyn JsonValue>) {
        self.table.add(&name, self.names.size());
        self.names.append(name);
        self.values.append(value);
    }
    fn index_of(&self, name: &str) -> i32 {
        let index = self.table.get(name);
        if index != -1 && self.names.at(index as usize).is_some_and(|n| n == name) {
            return index;
        }
        panic!("not implemented"); // Exact upstream fallback, outside the fixed dataset's queried names.
    }
    fn get(&self, name: &str) -> Option<&dyn JsonValue> {
        let index = self.index_of(name);
        if index == -1 {
            None
        } else {
            self.values.at(index as usize).map(|v| v.as_ref())
        }
    }
    fn size(&self) -> usize {
        self.names.size()
    }
    fn is_empty(&self) -> bool {
        self.names.is_empty()
    }
}
impl JsonValue for JsonObject {
    fn is_object(&self) -> bool {
        true
    }
    fn as_object(&self) -> &JsonObject {
        self
    }
}
struct Parser<'a> {
    input: &'a str,
    index: isize,
    line: usize,
    capture_start: isize,
    column: isize,
    current: Option<&'a str>,
    capture_buffer: String,
}
impl<'a> Parser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            input,
            index: -1,
            line: 1,
            capture_start: -1,
            column: 0,
            current: None,
            capture_buffer: String::new(),
        }
    }
    fn parse(&mut self) -> Box<dyn JsonValue> {
        self.read();
        self.skip_white_space();
        let result = self.read_value();
        self.skip_white_space();
        if !self.is_end_of_text() {
            panic!("{}", self.error("Unexpected character"));
        }
        result
    }
    fn read_value(&mut self) -> Box<dyn JsonValue> {
        match self.current {
            Some("n") => self.read_null(),
            Some("t") => self.read_true(),
            Some("f") => self.read_false(),
            Some("\"") => self.read_string(),
            Some("[") => self.read_array(),
            Some("{") => self.read_object(),
            Some("-" | "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9") => {
                self.read_number()
            }
            _ => panic!("{}", self.expected("value")),
        }
    }
    fn read_array(&mut self) -> Box<dyn JsonValue> {
        self.read();
        let mut array = JsonArray::new();
        self.skip_white_space();
        if self.read_char("]") {
            return Box::new(array);
        }
        loop {
            self.skip_white_space();
            array.add(self.read_value());
            self.skip_white_space();
            if !self.read_char(",") {
                break;
            }
        }
        if !self.read_char("]") {
            panic!("{}", self.expected("',' or ']'"));
        }
        Box::new(array)
    }
    fn read_object(&mut self) -> Box<dyn JsonValue> {
        self.read();
        let mut object = JsonObject::new();
        self.skip_white_space();
        if self.read_char("}") {
            return Box::new(object);
        }
        loop {
            self.skip_white_space();
            let name = self.read_name();
            self.skip_white_space();
            if !self.read_char(":") {
                panic!("{}", self.expected("':'"));
            }
            self.skip_white_space();
            object.add(name, self.read_value());
            self.skip_white_space();
            if !self.read_char(",") {
                break;
            }
        }
        if !self.read_char("}") {
            panic!("{}", self.expected("',' or '}'"));
        }
        Box::new(object)
    }
    fn read_name(&mut self) -> String {
        if self.current != Some("\"") {
            panic!("{}", self.expected("name"));
        }
        self.read_string_internal()
    }
    fn read_null(&mut self) -> Box<dyn JsonValue> {
        self.read();
        self.read_required_char("u");
        self.read_required_char("l");
        self.read_required_char("l");
        Box::new(JsonLiteral::new("null"))
    }
    fn read_true(&mut self) -> Box<dyn JsonValue> {
        self.read();
        self.read_required_char("r");
        self.read_required_char("u");
        self.read_required_char("e");
        Box::new(JsonLiteral::new("true"))
    }
    fn read_false(&mut self) -> Box<dyn JsonValue> {
        self.read();
        self.read_required_char("a");
        self.read_required_char("l");
        self.read_required_char("s");
        self.read_required_char("e");
        Box::new(JsonLiteral::new("false"))
    }
    fn read_required_char(&mut self, character: &str) {
        if !self.read_char(character) {
            panic!("{}", self.expected(&format!("'{character}'")));
        }
    }
    fn read_string(&mut self) -> Box<dyn JsonValue> {
        Box::new(JsonString {
            string: self.read_string_internal(),
        })
    }
    fn read_string_internal(&mut self) -> String {
        self.read();
        self.start_capture();
        while self.current != Some("\"") {
            if self.current == Some("\\") {
                self.pause_capture();
                self.read_escape();
                self.start_capture();
            } else {
                self.read();
            }
        }
        let string = self.end_capture();
        self.read();
        string
    }
    fn read_escape(&mut self) {
        self.read();
        match self.current {
            Some("\"" | "/" | "\\") => self.capture_buffer.push_str(self.current.unwrap()),
            Some("b") => self.capture_buffer.push('\x08'),
            Some("f") => self.capture_buffer.push('\x0c'),
            Some("n") => self.capture_buffer.push('\n'),
            Some("r") => self.capture_buffer.push('\r'),
            Some("t") => self.capture_buffer.push('\t'),
            _ => panic!("{}", self.expected("valid escape sequence")),
        }
        self.read();
    }
    fn read_number(&mut self) -> Box<dyn JsonValue> {
        self.start_capture();
        self.read_char("-");
        let first_digit = self.current;
        if !self.read_digit() {
            panic!("{}", self.expected("digit"));
        }
        if first_digit != Some("0") {
            while self.read_digit() {}
        }
        self.read_fraction();
        self.read_exponent();
        Box::new(JsonNumber {
            string: self.end_capture(),
        })
    }
    fn read_fraction(&mut self) -> bool {
        if !self.read_char(".") {
            return false;
        }
        if !self.read_digit() {
            panic!("{}", self.expected("digit"));
        }
        while self.read_digit() {}
        true
    }
    fn read_exponent(&mut self) -> bool {
        if !self.read_char("e") && !self.read_char("E") {
            return false;
        }
        if !self.read_char("+") {
            self.read_char("-");
        }
        if !self.read_digit() {
            panic!("{}", self.expected("digit"));
        }
        while self.read_digit() {}
        true
    }
    fn read_char(&mut self, character: &str) -> bool {
        if self.current != Some(character) {
            return false;
        }
        self.read();
        true
    }
    fn read_digit(&mut self) -> bool {
        if !self.is_digit() {
            return false;
        }
        self.read();
        true
    }
    fn skip_white_space(&mut self) {
        while self.is_white_space() {
            self.read();
        }
    }
    fn read(&mut self) {
        if self.current == Some("\n") {
            self.line += 1;
            self.column = 0;
        }
        self.index += 1;
        self.current = if self.index < self.input.len() as isize {
            Some(&self.input[self.index as usize..self.index as usize + 1])
        } else {
            None
        };
    }
    fn start_capture(&mut self) {
        self.capture_start = self.index;
    }
    fn pause_capture(&mut self) {
        let end = if self.current.is_none() {
            self.index
        } else {
            self.index - 1
        };
        self.capture_buffer.push_str(
            &self.input[self.capture_start as usize..((end + 1) as usize).min(self.input.len())],
        );
        self.capture_start = -1;
    }
    fn end_capture(&mut self) -> String {
        let end = if self.current.is_none() {
            self.index
        } else {
            self.index - 1
        };
        let part =
            &self.input[self.capture_start as usize..((end + 1) as usize).min(self.input.len())];
        let captured = if self.capture_buffer.is_empty() {
            part.to_string()
        } else {
            self.capture_buffer.push_str(part);
            std::mem::take(&mut self.capture_buffer)
        };
        self.capture_start = -1;
        captured
    }
    fn expected(&self, expected: &str) -> String {
        if self.is_end_of_text() {
            self.error("Unexpected end of input")
        } else {
            self.error(&format!("Expected {expected}"))
        }
    }
    fn error(&self, message: &str) -> String {
        format!(
            "{message} at {}:{} (offset {})",
            self.line,
            self.column - 1,
            self.index
        )
    }
    fn is_white_space(&self) -> bool {
        matches!(self.current, Some(" " | "\t" | "\n" | "\r"))
    }
    fn is_digit(&self) -> bool {
        matches!(
            self.current,
            Some("0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
        )
    }
    fn is_end_of_text(&self) -> bool {
        self.current.is_none()
    }
}
fn verify_result(result: &dyn JsonValue) -> bool {
    if !result.is_object() {
        return false;
    }
    if !result.as_object().get("head").unwrap().is_object() {
        return false;
    }
    if !result.as_object().get("operations").unwrap().is_array() {
        return false;
    }
    result
        .as_object()
        .get("operations")
        .unwrap()
        .as_array()
        .size()
        == 156
}
fn main() {
    let iterations = env::args()
        .nth(1)
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(1);
    let mut checksum = 0usize;
    for _ in 0..iterations {
        let result = Parser::new(INPUT).parse();
        assert!(
            verify_result(result.as_ref()),
            "AWFY Json verification failed"
        );
        checksum += result
            .as_object()
            .get("operations")
            .unwrap()
            .as_array()
            .size();
    }
    println!("{checksum}");
}
