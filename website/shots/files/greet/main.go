package main

import (
	"fmt"
	"strings"
)

func greet(name string) string {
	return "Hello, " + strings.ToUpper(name)
}

func main() {
	msg := greet("NotepadEX")
	fmt.Println(msg, count)
}
