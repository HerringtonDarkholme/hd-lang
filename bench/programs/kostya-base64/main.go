// I/O adapter of base64/go/benchmark.go and base64/go/base64/test.go at
// 83852b246c4f6342ba676d3f2eabc21c3089ef18 (MIT). See SOURCE.md.
package main

import (
	"fmt"
	"strings"

	"encoding/base64"
	"os"
	"strconv"
)

var (
	strSize = 131_072
	tries   = 8_192
)

type Encoding interface {
	EncodeToString([]byte) string
	DecodeString(string) ([]byte, error)
}

func verify(encoding Encoding) error {
	for _, fixture := range [][]string{
		{"hello", "aGVsbG8="},
		{"world", "d29ybGQ="},
	} {
		src := fixture[0]
		dst := fixture[1]
		encoded := encoding.EncodeToString([]byte(src))
		if encoded != dst {
			return fmt.Errorf("%+v != %+v\n", encoded, dst)
		}
		decoded, err := encoding.DecodeString(dst)
		if err != nil {
			return err
		}
		if string(decoded) != src {
			return fmt.Errorf("%+v != %+v\n", decoded, src)
		}
	}
	return nil
}

func Run(name string, encoding Encoding) error {
	err := verify(encoding)
	if err != nil {
		return err
	}

	bytes := []byte(strings.Repeat("a", strSize))
	str2 := encoding.EncodeToString(bytes)
	_, err = encoding.DecodeString(str2)
	if err != nil {
		return err
	}

	sizeEncoded, sizeDecoded := 0, 0

	{
		for i := 0; i < tries; i += 1 {
			sizeEncoded += len(encoding.EncodeToString(bytes))
		}

		for i := 0; i < tries; i += 1 {
			decoded, err := encoding.DecodeString(str2)
			if err != nil {
				return err
			}
			sizeDecoded += len(decoded)
		}
	}
	if err != nil {
		return err
	}
	fmt.Println(sizeEncoded)
	fmt.Println(sizeDecoded)

	return nil
}

func main() {
	var err error
	if len(os.Args) > 1 {
		strSize, err = strconv.Atoi(os.Args[1])
		if err != nil {
			panic(err)
		}
	}
	if len(os.Args) > 2 {
		tries, err = strconv.Atoi(os.Args[2])
		if err != nil {
			panic(err)
		}
	}
	if err = Run("", base64.StdEncoding); err != nil {
		panic(err)
	}
}
