package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"net"
	"net/http/httptest"
	"testing"
	"time"

	"github.com/df-mc/go-nethernet"
	"github.com/df-mc/go-nethernet/endpoint"
	"github.com/sandertv/gophertunnel/minecraft"
	"github.com/sandertv/gophertunnel/minecraft/protocol/packet"
)

func TestOfflineNetherNetLogin(t *testing.T) {
	// The listener rejects anonymous offers and checks the login against the SDP key.
	handler := endpoint.NewHandler()
	server := httptest.NewServer(handler)
	defer server.Close()
	cfg := minecraft.ListenConfig{AuthenticationDisabled: true}
	listener, err := cfg.ListenNetwork(minecraft.NetherNet{Signaling: handler}, "")
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	ctx, cancel := context.WithTimeout(t.Context(), 15*time.Second)
	defer cancel()
	spawned := make(chan error, 1)
	go func() {
		peer, err := listener.Accept()
		if err != nil {
			spawned <- err
			return
		}
		defer peer.Close()
		spawned <- peer.(*minecraft.Conn).StartGameContext(ctx, minecraft.GameData{EntityRuntimeID: 1})
	}()
	conn, err := dialOffline(ctx, minecraft.Dialer{}, server.URL)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if err := <-spawned; err != nil {
		t.Fatal(err)
	}
}

func TestNetherNetCaptureDirections(t *testing.T) {
	remote := &nethernet.Addr{NetworkID: "http://127.0.0.1:19140", ConnectionID: 37}
	local := &nethernet.Addr{NetworkID: "9001", ConnectionID: 37}
	var out bytes.Buffer
	_, cancel := context.WithCancelCause(t.Context())
	defer cancel(nil)
	c := newCapture(&out, remote.NetworkID, cancel)
	c.packet(packet.Header{PacketID: packet.IDLogin}, nil, local, remote)
	c.packet(packet.Header{PacketID: packet.IDPlayStatus}, nil, remote, local)
	decoder := json.NewDecoder(&out)
	for _, direction := range []string{"c2s", "s2c"} {
		var record captureRecord
		if err := decoder.Decode(&record); err != nil {
			t.Fatal(err)
		}
		if record.Dir != direction {
			t.Fatalf("got %q, want %q", record.Dir, direction)
		}
	}
}

func TestCaptureIncludesHeaderAndBothDirections(t *testing.T) {
	var out bytes.Buffer
	ctx, cancel := context.WithCancelCause(context.Background())
	defer cancel(nil)
	remote := &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1), Port: 19132}
	local := &net.UDPAddr{IP: net.IPv4(127, 0, 0, 1), Port: 40000}
	capture := newCapture(&out, remote.String(), cancel)
	header := packet.Header{PacketID: 193, SenderSubClient: 1, TargetSubClient: 2}
	capture.packet(header, []byte{0xab, 0xcd}, local, remote)
	capture.packet(header, []byte{0xef}, remote, local)
	decoder := json.NewDecoder(&out)
	for i, direction := range []string{"c2s", "s2c"} {
		var record captureRecord
		if err := decoder.Decode(&record); err != nil {
			t.Fatal(err)
		}
		wantHex := "c149abcd"
		if i == 1 {
			wantHex = "c149ef"
		}
		if record.Seq != uint64(i) || record.Dir != direction || record.ID != 193 || record.Hex != wantHex || record.TimeMS < 0 {
			t.Fatalf("unexpected record: %+v", record)
		}
	}
	if ctx.Err() != nil {
		t.Fatal(context.Cause(ctx))
	}
}

type brokenWriter struct{}

func (brokenWriter) Write([]byte) (int, error) { return 0, errors.New("capture disk failure") }

func TestCaptureFailureCancelsSession(t *testing.T) {
	ctx, cancel := context.WithCancelCause(context.Background())
	defer cancel(nil)
	capture := newCapture(brokenWriter{}, "server", cancel)
	capture.packet(packet.Header{PacketID: packet.IDText}, nil, &net.UDPAddr{}, &net.UDPAddr{})
	if context.Cause(ctx) == nil || capture.err == nil {
		t.Fatal("capture failure was not propagated")
	}
}

func TestScenarioValidation(t *testing.T) {
	for _, scenario := range []scenario{
		{IdleMS: -1},
		{Steps: []step{{AfterMS: -1, Kind: "chat", Text: "hello"}}},
		{Steps: []step{{Kind: "unknown", Text: "hello"}}},
		{Steps: []step{{Kind: "chat"}}},
		// Interactions only make sense while the client ticks like vanilla.
		{Steps: []step{{Kind: "click"}}},
		{Steps: []step{{Kind: "use"}}},
		{AuthInput: true, Steps: []step{{Kind: "move"}}},
		{AuthInput: true, Steps: []step{{Kind: "drop", Slot: 36, Count: 1}}},
		{AuthInput: true, Steps: []step{{Kind: "select", Slot: 9}}},
	} {
		if err := scenario.validate(); err == nil {
			t.Fatalf("accepted invalid scenario: %+v", scenario)
		}
	}
	if err := (scenario{IdleMS: 10, Steps: []step{{AfterMS: 1, Kind: "chat", Text: "hello"}, {Kind: "command", Text: "/say hi"}}}).validate(); err != nil {
		t.Fatal(err)
	}
	if err := (scenario{AuthInput: true, Steps: []step{{Kind: "move", Ticks: 2}, {Kind: "click", Face: 1}, {Kind: "drop", Slot: 35, Count: 64}, {Kind: "use"}, {Kind: "release"}, {Kind: "consume"}}}).validate(); err != nil {
		t.Fatal(err)
	}
}
