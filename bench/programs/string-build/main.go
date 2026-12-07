// string-build: append 3M pieces to one string. Prints its length.
package main

import (
	"fmt"
	"strings"
)

const n = 100_000

func main() {
	var b strings.Builder
	for i := 0; i < n; i++ {
		fmt.Fprintf(&b, "part-%d;", i)
	}
	if b.Len() != 1_088_890 { panic("wrong string length") }
}
