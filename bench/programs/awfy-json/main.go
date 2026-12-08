// Port of AWFY benchmarks/JavaScript/json.js and the used Vector methods in
// benchmarks/JavaScript/som.js, revision 715573ac44d59a449eea593ceb3709fcb6b0cbf1.
// Copyright (c) 2015-2016 Stefan Marr. MIT; full notice in LICENSE.
// Preserves parser methods, polymorphic values, explicit fixed-array Vector
// copying, and the 32-slot HashIndexTable. No standard JSON or map implementation.
package main

import (
	_ "embed"
	"fmt"
	"os"
	"strconv"
)

//go:embed input.json
var input string

type Vector[T any] struct {
	storage           []T
	firstIdx, lastIdx int
}

func (v *Vector[T]) At(index int) T {
	if v.storage == nil || index >= len(v.storage) {
		var zero T
		return zero
	}
	return v.storage[index]
}
func (v *Vector[T]) Append(element T) {
	if v.storage == nil {
		v.storage = make([]T, 10)
	} else if v.lastIdx >= len(v.storage) {
		replacement := make([]T, len(v.storage)*2)
		copy(replacement, v.storage)
		v.storage = replacement
	}
	v.storage[v.lastIdx] = element
	v.lastIdx++
}
func (v *Vector[T]) Size() int     { return v.lastIdx - v.firstIdx }
func (v *Vector[T]) IsEmpty() bool { return v.lastIdx == v.firstIdx }

type HashIndexTable struct{ hashTable [32]uint8 }

func (t *HashIndexTable) hashSlotFor(name string) int {
	return len(name) * 1402589 & (len(t.hashTable) - 1)
}
func (t *HashIndexTable) Add(name string, index int) {
	slot := t.hashSlotFor(name)
	if index < 0xff {
		t.hashTable[slot] = uint8(index + 1)
	} else {
		t.hashTable[slot] = 0
	}
}
func (t *HashIndexTable) Get(name string) int { return int(t.hashTable[t.hashSlotFor(name)]) - 1 }

type JsonValue interface {
	IsObject() bool
	IsArray() bool
	IsNumber() bool
	IsString() bool
	IsBoolean() bool
	IsTrue() bool
	IsFalse() bool
	IsNull() bool
	AsObject() *JsonObject
	AsArray() *JsonArray
}
type BaseJsonValue struct{}

func (BaseJsonValue) IsObject() bool        { return false }
func (BaseJsonValue) IsArray() bool         { return false }
func (BaseJsonValue) IsNumber() bool        { return false }
func (BaseJsonValue) IsString() bool        { return false }
func (BaseJsonValue) IsBoolean() bool       { return false }
func (BaseJsonValue) IsTrue() bool          { return false }
func (BaseJsonValue) IsFalse() bool         { return false }
func (BaseJsonValue) IsNull() bool          { return false }
func (BaseJsonValue) AsObject() *JsonObject { panic("Not an object") }
func (BaseJsonValue) AsArray() *JsonArray   { panic("Not an array") }

type JsonArray struct {
	BaseJsonValue
	values Vector[JsonValue]
}

func (a *JsonArray) Add(value JsonValue) *JsonArray {
	if value == nil {
		panic("value is null")
	}
	a.values.Append(value)
	return a
}
func (a *JsonArray) Size() int               { return a.values.Size() }
func (a *JsonArray) Get(index int) JsonValue { return a.values.At(index) }
func (*JsonArray) IsArray() bool             { return true }
func (a *JsonArray) AsArray() *JsonArray     { return a }

type JsonLiteral struct {
	BaseJsonValue
	value                       string
	null, trueValue, falseValue bool
}

func NewJsonLiteral(value string) *JsonLiteral {
	return &JsonLiteral{value: value, null: value == "null", trueValue: value == "true", falseValue: value == "false"}
}

var nullLiteral = NewJsonLiteral("null")
var trueLiteral = NewJsonLiteral("true")
var falseLiteral = NewJsonLiteral("false")

func (l *JsonLiteral) String() string  { return l.value }
func (l *JsonLiteral) IsNull() bool    { return l.null }
func (l *JsonLiteral) IsTrue() bool    { return l.trueValue }
func (l *JsonLiteral) IsFalse() bool   { return l.falseValue }
func (l *JsonLiteral) IsBoolean() bool { return l.trueValue || l.falseValue }

type JsonNumber struct {
	BaseJsonValue
	text string
}

func NewJsonNumber(text string) *JsonNumber { return &JsonNumber{text: text} }
func (n *JsonNumber) String() string        { return n.text }
func (*JsonNumber) IsNumber() bool          { return true }

type JsonString struct {
	BaseJsonValue
	text string
}

func (*JsonString) IsString() bool { return true }

type JsonObject struct {
	BaseJsonValue
	names  Vector[string]
	values Vector[JsonValue]
	table  HashIndexTable
}

func (o *JsonObject) Add(name string, value JsonValue) *JsonObject {
	if value == nil {
		panic("value is null")
	}
	o.table.Add(name, o.names.Size())
	o.names.Append(name)
	o.values.Append(value)
	return o
}
func (o *JsonObject) Get(name string) JsonValue {
	index := o.indexOf(name)
	if index == -1 {
		return nil
	}
	return o.values.At(index)
}
func (o *JsonObject) Size() int             { return o.names.Size() }
func (o *JsonObject) IsEmpty() bool         { return o.names.IsEmpty() }
func (*JsonObject) IsObject() bool          { return true }
func (o *JsonObject) AsObject() *JsonObject { return o }
func (o *JsonObject) indexOf(name string) int {
	index := o.table.Get(name)
	if index != -1 && name == o.names.At(index) {
		return index
	}
	panic("not implemented") // Exact upstream fallback; fixed dataset queries hit the table.
}

type ParseException struct {
	message              string
	offset, line, column int
}

func (e ParseException) Error() string { return e.message }

type Parser struct {
	input                             string
	index, line, captureStart, column int
	current, captureBuffer            string
}

func NewParser(text string) *Parser {
	return &Parser{input: text, index: -1, line: 1, captureStart: -1, column: 0, current: "", captureBuffer: ""}
}
func (p *Parser) Parse() JsonValue {
	p.read()
	p.skipWhiteSpace()
	result := p.readValue()
	p.skipWhiteSpace()
	if !p.isEndOfText() {
		panic(p.error("Unexpected character"))
	}
	return result
}
func (p *Parser) readValue() JsonValue {
	switch p.current {
	case "n":
		return p.readNull()
	case "t":
		return p.readTrue()
	case "f":
		return p.readFalse()
	case "\"":
		return p.readString()
	case "[":
		return p.readArray()
	case "{":
		return p.readObject()
	case "-", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9":
		return p.readNumber()
	default:
		panic(p.expected("value"))
	}
}
func (p *Parser) readArray() JsonValue {
	p.read()
	array := &JsonArray{}
	p.skipWhiteSpace()
	if p.readChar("]") {
		return array
	}
	for {
		p.skipWhiteSpace()
		array.Add(p.readValue())
		p.skipWhiteSpace()
		if !p.readChar(",") {
			break
		}
	}
	if !p.readChar("]") {
		panic(p.expected("',' or ']'"))
	}
	return array
}
func (p *Parser) readObject() JsonValue {
	p.read()
	object := &JsonObject{}
	p.skipWhiteSpace()
	if p.readChar("}") {
		return object
	}
	for {
		p.skipWhiteSpace()
		name := p.readName()
		p.skipWhiteSpace()
		if !p.readChar(":") {
			panic(p.expected("':'"))
		}
		p.skipWhiteSpace()
		object.Add(name, p.readValue())
		p.skipWhiteSpace()
		if !p.readChar(",") {
			break
		}
	}
	if !p.readChar("}") {
		panic(p.expected("',' or '}'"))
	}
	return object
}
func (p *Parser) readName() string {
	if p.current != "\"" {
		panic(p.expected("name"))
	}
	return p.readStringInternal()
}
func (p *Parser) readNull() JsonValue {
	p.read()
	p.readRequiredChar("u")
	p.readRequiredChar("l")
	p.readRequiredChar("l")
	return nullLiteral
}
func (p *Parser) readTrue() JsonValue {
	p.read()
	p.readRequiredChar("r")
	p.readRequiredChar("u")
	p.readRequiredChar("e")
	return trueLiteral
}
func (p *Parser) readFalse() JsonValue {
	p.read()
	p.readRequiredChar("a")
	p.readRequiredChar("l")
	p.readRequiredChar("s")
	p.readRequiredChar("e")
	return falseLiteral
}
func (p *Parser) readRequiredChar(character string) {
	if !p.readChar(character) {
		panic(p.expected("'" + character + "'"))
	}
}
func (p *Parser) readString() JsonValue { return &JsonString{text: p.readStringInternal()} }
func (p *Parser) readStringInternal() string {
	p.read()
	p.startCapture()
	for p.current != "\"" {
		if p.current == "\\" {
			p.pauseCapture()
			p.readEscape()
			p.startCapture()
		} else {
			p.read()
		}
	}
	text := p.endCapture()
	p.read()
	return text
}
func (p *Parser) readEscape() {
	p.read()
	switch p.current {
	case "\"", "/", "\\":
		p.captureBuffer += p.current
	case "b":
		p.captureBuffer += "\b"
	case "f":
		p.captureBuffer += "\f"
	case "n":
		p.captureBuffer += "\n"
	case "r":
		p.captureBuffer += "\r"
	case "t":
		p.captureBuffer += "\t"
	default:
		panic(p.expected("valid escape sequence"))
	}
	p.read()
}
func (p *Parser) readNumber() JsonValue {
	p.startCapture()
	p.readChar("-")
	firstDigit := p.current
	if !p.readDigit() {
		panic(p.expected("digit"))
	}
	if firstDigit != "0" {
		for p.readDigit() {
		}
	}
	p.readFraction()
	p.readExponent()
	return NewJsonNumber(p.endCapture())
}
func (p *Parser) readFraction() bool {
	if !p.readChar(".") {
		return false
	}
	if !p.readDigit() {
		panic(p.expected("digit"))
	}
	for p.readDigit() {
	}
	return true
}
func (p *Parser) readExponent() bool {
	if !p.readChar("e") && !p.readChar("E") {
		return false
	}
	if !p.readChar("+") {
		p.readChar("-")
	}
	if !p.readDigit() {
		panic(p.expected("digit"))
	}
	for p.readDigit() {
	}
	return true
}
func (p *Parser) readChar(character string) bool {
	if p.current != character {
		return false
	}
	p.read()
	return true
}
func (p *Parser) readDigit() bool {
	if !p.isDigit() {
		return false
	}
	p.read()
	return true
}
func (p *Parser) skipWhiteSpace() {
	for p.isWhiteSpace() {
		p.read()
	}
}
func (p *Parser) read() {
	if p.current == "\n" {
		p.line++
		p.column = 0
	}
	p.index++
	if p.index < len(p.input) {
		p.current = p.input[p.index : p.index+1]
	} else {
		p.current = ""
	}
}
func (p *Parser) startCapture() { p.captureStart = p.index }
func (p *Parser) pauseCapture() {
	end := p.index - 1
	if p.current == "" {
		end = p.index
	}
	stop := end + 1
	if stop > len(p.input) {
		stop = len(p.input)
	}
	p.captureBuffer += p.input[p.captureStart:stop]
	p.captureStart = -1
}
func (p *Parser) endCapture() string {
	end := p.index - 1
	if p.current == "" {
		end = p.index
	}
	stop := end + 1
	if stop > len(p.input) {
		stop = len(p.input)
	}
	var captured string
	if p.captureBuffer == "" {
		captured = p.input[p.captureStart:stop]
	} else {
		p.captureBuffer += p.input[p.captureStart:stop]
		captured = p.captureBuffer
		p.captureBuffer = ""
	}
	p.captureStart = -1
	return captured
}
func (p *Parser) expected(expected string) ParseException {
	if p.isEndOfText() {
		return p.error("Unexpected end of input")
	}
	return p.error("Expected " + expected)
}
func (p *Parser) error(message string) ParseException {
	return ParseException{message: fmt.Sprintf("%s at %d:%d", message, p.line, p.column-1), offset: p.index, line: p.line, column: p.column - 1}
}
func (p *Parser) isWhiteSpace() bool {
	return p.current == " " || p.current == "\t" || p.current == "\n" || p.current == "\r"
}
func (p *Parser) isDigit() bool {
	return p.current == "0" || p.current == "1" || p.current == "2" || p.current == "3" || p.current == "4" || p.current == "5" || p.current == "6" || p.current == "7" || p.current == "8" || p.current == "9"
}
func (p *Parser) isEndOfText() bool { return p.current == "" }
func verifyResult(result JsonValue) bool {
	if !result.IsObject() {
		return false
	}
	if !result.AsObject().Get("head").IsObject() {
		return false
	}
	if !result.AsObject().Get("operations").IsArray() {
		return false
	}
	return result.AsObject().Get("operations").AsArray().Size() == 156
}
func main() {
	iterations := 1
	if len(os.Args) > 1 {
		value, err := strconv.Atoi(os.Args[1])
		if err != nil {
			panic(err)
		}
		iterations = value
	}
	checksum := 0
	for iteration := 0; iteration < iterations; iteration++ {
		result := NewParser(input).Parse()
		if !verifyResult(result) {
			panic("AWFY Json verification failed")
		}
		checksum += result.AsObject().Get("operations").AsArray().Size()
	}
	fmt.Println(checksum)
}
