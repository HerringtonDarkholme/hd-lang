// Regex over a generated request log: addresses by a class pattern
// (FindAllStringIndex), slow requests line by line (MatchString), ids
// replaced (ReplaceAllLiteralString), and one capture-group search per error
// line.
//
// Ported from main.hd with Go's std regexp, an RE2 engine as hd's std.regex
// is. The replacement has no `$`, so it is literal, as hd copies a template
// with no `$` without expanding it.
package main

import (
	"fmt"
	"regexp"
	"strconv"
	"strings"
)

func main() {
	var log strings.Builder
	for row := 0; row < 30000; row++ {
		level := "INFO"
		if row%23 == 0 {
			level = "ERROR"
		} else if row%7 == 0 {
			level = "WARN"
		}
		fmt.Fprintf(&log, "2026-11-22T%d:%d:%d %s user%d@mail%d.example.com GET /api/v%d/items/%d took %dms\n",
			10+row%12, 10+row%50, 10+row%49, level, row%977, row%13, row%3, row*31%100000, row*7%1500)
	}
	text := log.String()
	addresses := regexp.MustCompile(`[a-z0-9.]+@[a-z0-9]+\.example\.com`)
	slow := regexp.MustCompile(`took [0-9][0-9][0-9][0-9]ms`)
	ids := regexp.MustCompile(`/items/[0-9]+`)
	who := regexp.MustCompile(`ERROR user([0-9]+)@mail([0-9]+)`)
	sum := 0
	for _, found := range addresses.FindAllStringIndex(text, -1) {
		sum += found[1] - found[0]
	}
	slowLines, errorUsers := 0, 0
	for rest := text; rest != ""; {
		var line string
		line, rest, _ = strings.Cut(rest, "\n")
		if slow.MatchString(line) {
			slowLines++
		}
		if groups := who.FindStringSubmatch(line); groups != nil {
			user, err := strconv.Atoi(groups[1])
			if err != nil {
				panic(err)
			}
			mail, err := strconv.Atoi(groups[2])
			if err != nil {
				panic(err)
			}
			errorUsers += user*13 + mail
		}
	}
	masked := ids.ReplaceAllLiteralString(text, "/items/:id")
	fmt.Println(sum, slowLines, errorUsers, len(masked))
}
