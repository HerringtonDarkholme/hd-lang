// structure-walk: validate records by walking their fields and applying the
// rules attached to each field.
//
// Ported from main.hd. Go has no compile-time structure reflection, so the
// port writes out what hd generates for `impl Validate for Signup by
// Structure`, as a code generator would rather than package reflect: a walk
// that visits each field with its static field record, whose facts are a
// list of interface values that find looks up by concrete type at run time.
// Go has no generic methods, so the walker has one member method per field
// type, as an encoding visitor does. A value is validated through a pointer,
// where main.hd copies it.
package main

import (
	"fmt"
	"strings"
)

// facts are the rules attached to one field.
type facts []any

// find returns the fact whose concrete type is F, if any.
func find[F any](items facts) (F, bool) {
	for _, item := range items {
		if found, ok := item.(F); ok {
			return found, true
		}
	}
	var zero F
	return zero, false
}

// fieldInfo is what the walk tells a walker about one field.
type fieldInfo struct {
	name  string
	facts facts
}

type validationContext struct{ errors int }

func (c *validationContext) reject() { c.errors++ }

type length struct{ minimum, maximum int }

func (r length) apply(value string, context *validationContext) {
	if size := len(value); size < r.minimum || size > r.maximum {
		context.reject()
	}
}

type prefix struct{ text string }

func (r prefix) apply(value string, context *validationContext) {
	if !strings.HasPrefix(value, r.text) {
		context.reject()
	}
}

type contains struct{ text string }

func (r contains) apply(value string, context *validationContext) {
	if !strings.Contains(value, r.text) {
		context.reject()
	}
}

type excludes struct{ text string }

func (r excludes) apply(value string, context *validationContext) {
	if strings.Contains(value, r.text) {
		context.reject()
	}
}

type minU8 struct{ value uint8 }

func (r minU8) apply(value uint8, context *validationContext) {
	if value < r.value {
		context.reject()
	}
}

type maxU8 struct{ value uint8 }

func (r maxU8) apply(value uint8, context *validationContext) {
	if value > r.value {
		context.reject()
	}
}

func applyStringFacts(value string, items facts, context *validationContext) {
	if rule, ok := find[length](items); ok {
		rule.apply(value, context)
	}
	if rule, ok := find[prefix](items); ok {
		rule.apply(value, context)
	}
	if rule, ok := find[contains](items); ok {
		rule.apply(value, context)
	}
	if rule, ok := find[excludes](items); ok {
		rule.apply(value, context)
	}
}

func applyU8Facts(value uint8, items facts, context *validationContext) {
	if rule, ok := find[minU8](items); ok {
		rule.apply(value, context)
	}
	if rule, ok := find[maxU8](items); ok {
		rule.apply(value, context)
	}
}

// walker is the protocol that walks a value field by field.
type walker interface {
	memberString(field *fieldInfo, value string) error
	memberU8(field *fieldInfo, value uint8) error
}

// structure is a type whose fields a walker can visit, with their facts.
type structure interface {
	walk(w walker) error
}

type validationWalker struct{ context *validationContext }

func (w *validationWalker) memberString(field *fieldInfo, value string) error {
	applyStringFacts(value, field.facts, w.context)
	return nil
}

func (w *validationWalker) memberU8(field *fieldInfo, value uint8) error {
	applyU8Facts(value, field.facts, w.context)
	return nil
}

func validateValue(value structure) int {
	context := &validationContext{}
	_ = value.walk(&validationWalker{context})
	return context.errors
}

type signup struct {
	username, email, password string
	age                       uint8
}

var signupFields = [4]fieldInfo{
	{"username", facts{length{3, 40}, prefix{"user_"}, excludes{"admin"}}},
	{"email", facts{length{5, 120}, contains{"@"}}},
	{"password", facts{length{12, 256}}},
	{"age", facts{minU8{18}, maxU8{130}}},
}

func (s *signup) walk(w walker) error {
	if err := w.memberString(&signupFields[0], s.username); err != nil {
		return err
	}
	if err := w.memberString(&signupFields[1], s.email); err != nil {
		return err
	}
	if err := w.memberString(&signupFields[2], s.password); err != nil {
		return err
	}
	return w.memberU8(&signupFields[3], s.age)
}

func validate(value *signup) int { return validateValue(value) }

func main() {
	values := []signup{
		{"user_alice", "alice@example.com", "correct-horse-battery", 42},
		{"x", "missing-at", "short", 12},
		{"user_admin", "@x", "long-enough-password", 200},
		{"guest_user", "guest@example.com", "another-long-password", 18},
	}
	controls := [4]int{validate(&values[0]), validate(&values[1]), validate(&values[2]), validate(&values[3])}
	if controls != [4]int{0, 5, 3, 1} {
		panic("validation controls disagree")
	}
	checksum := 0
	for i := 0; i < 87_500; i++ {
		checksum += validate(&values[0])
		checksum += validate(&values[1])
		checksum += validate(&values[2])
		checksum += validate(&values[3])
	}
	fmt.Println(checksum)
}
