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

func sliceEnd(start uint64, length uint64) uint64 {
    end := start + length
    if end < start { return ^uint64(0) }
    if end > (uint64(1) << 63) - 1 { return ^uint64(0) - 1 }
    return end
}

func packedFields(x uint64, y uint64) uint64 {
    return ((x & 0xffffffff) << 32) | (y & 0xffffffff)
}

func saturatingCounter(x uint64, y uint64) uint64 {
    sum := x + y
    if sum < x { return ^uint64(0) }
    return sum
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
        case "slice-range": value = sliceEnd(x, y)
        case "packed-fields": value = packedFields(x, y)
        case "saturating-counter": value = saturatingCounter(x, y)
        default: fmt.Fprintln(os.Stderr, "Unknown scalar contract"); os.Exit(2)
        }
        if _, err := fmt.Fprintln(writer, value); err != nil { os.Exit(2) }
    }
    if err := writer.Flush(); err != nil { os.Exit(2) }
}
