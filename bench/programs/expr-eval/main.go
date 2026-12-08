// Parse and evaluate arithmetic: recursive syntax trees, a type switch, and
// error propagation.
//
// Ported from main.hd: the same recursive-descent parser over a []rune,
// heap-allocated nodes behind an interface, and an error returned by every
// step. An error is a sentinel value, as main.hd's are string literals.
package main

import (
	"errors"
	"fmt"
	"unicode"
)

type expr interface{}

type number struct{ value int64 }

type binary struct {
	op          rune
	left, right expr
}

var (
	errValue    = errors.New("expected a value")
	errClosing  = errors.New("expected a closing parenthesis")
	errNumber   = errors.New("expected a number")
	errTrailing = errors.New("unexpected trailing input")
	errDivision = errors.New("division by zero")
	errOperator = errors.New("unknown operator")
)

type parser struct {
	chars []rune
	at    int
}

func (p *parser) whitespace() {
	for p.at < len(p.chars) && unicode.IsSpace(p.chars[p.at]) {
		p.at++
	}
}

func isDigit(c rune) bool { return c >= '0' && c <= '9' }

func (p *parser) atom() (expr, error) {
	p.whitespace()
	if p.at == len(p.chars) {
		return nil, errValue
	}
	c := p.chars[p.at]
	if c == '(' {
		p.at++
		value, err := p.expression()
		if err != nil {
			return nil, err
		}
		p.whitespace()
		if p.at == len(p.chars) || p.chars[p.at] != ')' {
			return nil, errClosing
		}
		p.at++
		return value, nil
	}
	if c == '-' {
		p.at++
		right, err := p.atom()
		if err != nil {
			return nil, err
		}
		return &binary{'-', &number{0}, right}, nil
	}
	if !isDigit(c) {
		return nil, errNumber
	}
	var value int64
	for p.at < len(p.chars) && isDigit(p.chars[p.at]) {
		value = value*10 + int64(p.chars[p.at]-'0')
		p.at++
	}
	return &number{value}, nil
}

func (p *parser) term() (expr, error) {
	left, err := p.atom()
	if err != nil {
		return nil, err
	}
	for {
		p.whitespace()
		if p.at == len(p.chars) {
			break
		}
		op := p.chars[p.at]
		if op != '*' && op != '/' {
			break
		}
		p.at++
		right, err := p.atom()
		if err != nil {
			return nil, err
		}
		left = &binary{op, left, right}
	}
	return left, nil
}

func (p *parser) expression() (expr, error) {
	left, err := p.term()
	if err != nil {
		return nil, err
	}
	for {
		p.whitespace()
		if p.at == len(p.chars) {
			break
		}
		op := p.chars[p.at]
		if op != '+' && op != '-' {
			break
		}
		p.at++
		right, err := p.term()
		if err != nil {
			return nil, err
		}
		left = &binary{op, left, right}
	}
	return left, nil
}

func parse(text string) (expr, error) {
	p := &parser{chars: []rune(text)}
	root, err := p.expression()
	if err != nil {
		return nil, err
	}
	p.whitespace()
	if p.at != len(p.chars) {
		return nil, errTrailing
	}
	return root, nil
}

func evaluate(node expr) (int64, error) {
	switch n := node.(type) {
	case *number:
		return n.value, nil
	case *binary:
		a, err := evaluate(n.left)
		if err != nil {
			return 0, err
		}
		b, err := evaluate(n.right)
		if err != nil {
			return 0, err
		}
		switch n.op {
		case '+':
			return a + b, nil
		case '-':
			return a - b, nil
		case '*':
			return a * b, nil
		case '/':
			if b == 0 {
				return 0, errDivision
			}
			return a / b, nil
		}
	}
	return 0, errOperator
}

func main() {
	inputs := []string{
		"(12 + 7) * (31 - 4) / 3",
		"91 - (8 * 7) + 6 * (5 + 4)",
		"-(17 + 9) * 3 + 400 / 8",
		"3 * (2 + (11 - 4) * 5) - 18",
		"100 / (3 - 3)",
		"7 + (2 * 9",
	}
	var total int64
	errorCount := 0
	for round := 0; round < 252000; round++ {
		var text string
		switch {
		case round%1000 == 0:
			text = inputs[5]
		case round%1000 == 1:
			text = inputs[4]
		default:
			text = inputs[round%4]
		}
		tree, err := parse(text)
		if err != nil {
			errorCount++
			continue
		}
		for i := 0; i < 16; i++ {
			value, err := evaluate(tree)
			if err != nil {
				errorCount++
			} else {
				total += value
			}
		}
	}
	fmt.Println(total, errorCount)
}
