package main

import (
	"bytes"
	"testing"
)

func TestCorpusOperations(t *testing.T) {
	cases, err := codecCases(defaultCorpus())
	if err != nil {
		t.Fatal(err)
	}
	batches, err := batchCases(defaultCorpus())
	if err != nil {
		t.Fatal(err)
	}
	for _, c := range append(cases, batches...) {
		t.Run(c.area+"/"+c.name+"/"+c.operation, func(t *testing.T) { c.run() })
	}
}

func TestPayload(t *testing.T) {
	for _, size := range sizes {
		p := payload(size)
		if len(p) != size || p[0] != 0xfe {
			t.Fatal("invalid payload")
		}
		for i := 1; i < size; i++ {
			if p[i] != byte(i%251) {
				t.Fatal("invalid pattern")
			}
		}
		if !bytes.Equal(p, payload(size)) {
			t.Fatal("non-deterministic payload")
		}
	}
}

func BenchmarkCodec(b *testing.B) {
	cases, err := codecCases(defaultCorpus())
	if err != nil {
		b.Fatal(err)
	}
	for _, c := range cases {
		b.Run(c.name+"/"+c.operation, func(b *testing.B) {
			b.ReportAllocs()
			b.SetBytes(int64(c.size))
			for b.Loop() {
				c.run()
			}
		})
	}
}
