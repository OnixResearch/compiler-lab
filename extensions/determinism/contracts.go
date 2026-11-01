package main

import (
    "bufio"
    "fmt"
    "io"
    "os"
)

func signedScale(x uint64, y uint64) uint64 {
    return uint64(int64(x) >> (y & 63))
}

func mix64(x uint64, y uint64) uint64 {
    z := x + y
    z = (z ^ (z >> 30)) * uint64(0xbf58476d1ce4e5b9)
    z = (z ^ (z >> 27)) * uint64(0x94d049bb133111eb)
    return z ^ (z >> 31)
}

func main() {
    if len(os.Args) != 2 { os.Exit(2) }
    input, err := os.Open(os.Args[1])
    if err != nil { fmt.Fprintln(os.Stderr, err); os.Exit(2) }
    defer input.Close()
    reader := bufio.NewReader(input)
    writer := bufio.NewWriter(os.Stdout)
    for {
        var name string
        var x, y uint64
        count, err := fmt.Fscan(reader, &name, &x, &y)
        if err == io.EOF && count == 0 { break }
        if err != nil || count != 3 { fmt.Fprintln(os.Stderr, "Invalid input row"); os.Exit(2) }
        var value uint64
        switch name {
        case "signed-scale": value = signedScale(x, y)
        case "mix64": value = mix64(x, y)
        default: fmt.Fprintln(os.Stderr, "Unknown scalar contract"); os.Exit(2)
        }
        if _, err := fmt.Fprintln(writer, value); err != nil { os.Exit(2) }
    }
    if err := writer.Flush(); err != nil { os.Exit(2) }
}
