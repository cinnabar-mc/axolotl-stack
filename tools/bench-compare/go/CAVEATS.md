# Go comparison benchmark caveats

## Reproducible dependencies

The codec and batch adapters use this gophertunnel pin.

| Imported module | Replacement fork | Exact commit | Go pseudo-version |
| --- | --- | --- | --- |
| github.com/sandertv/gophertunnel | github.com/HashimTheArab/gophertunnel | 80c811b6186016b3860c358368cfa47e507f26e9 | v1.25.3-0.20260928233358-80c811b61860 |

## Inputs and measured boundaries

The source of truth is `crates/valentine_gen/protocolgen/testdata/bench/manifest.json` and its committed binaries, from protocolgen commit `7b2e47c463fa425e25004673cf8960753dd2ff12`. Each file's SHA-256, packet count, and packet IDs are checked. No fixtures are regenerated. The original protocolgen benchmarks are a separate historical baseline, not another name for this newly pinned Go implementation.

`codec` uses `testing.Benchmark` (normal adaptive Go duration) and emits JSONL only to stdout. Each supported nonbatch packet has real typed `decode` and `encode` operations. Decode includes the entry-length varuint, packet-header varuint, and typed body; it requires exact consumption. Encode begins with an already decoded packet and writes header/body through a reusable scratch buffer into a reusable length-prefixed output buffer. Pools correspond to the **sender** (`NewClientPool` for client packets, `NewServerPool` for server packets). Reader limits are enabled only for client-sent packets, matching the reference. The corpus encoder is newer than this requested master pin; typed decode failures or differing re-encodings exclude that case and emit a JSON coverage record on stderr with the reason. Corpus hash/framing/manifest failures remain fatal. No raw-byte fallback measurements are used.

Batch `decode_batch` uses gophertunnel `Decoder.DecodeFunc`, including `0xfe`, all entry lengths and headers, and typed body decoding. The reusable source exposes `ReadPacket` so large batches do not truncate at the decoder's plain-reader buffer limit. `encode_batch` marshals every typed packet using reusable per-entry buffers and calls `Encoder.Encode`. Both encode setups require byte-for-byte equality before timing. Encryption and negotiated compression are disabled for these batch operations.

The four batch fixtures additionally have `compress`/`decompress` rows using the public `packet.FlateCompression` API: raw DEFLATE, library default level 6, input is the length-prefixed entries **excluding** the `0xfe` marker. Decompression uses the exact expected uncompressed length as its limit. These rows are compression-only, not typed decode or compressed-frame decoding. Public methods return allocated owned output (library internal pools remain enabled). No compressed-byte identity with another implementation is assumed; setup verifies exact decompression equality.

Supported batches also have `decode_compressed_batch`: setup constructs `0xfe`, the public DEFLATE compression ID, and compressed entries; a reusable decoder has compression enabled and calls `DecodeFunc` with the same typed callback. Timing includes the selector, decompression, entry framing, headers, typed bodies and buffer-pool lifecycle. It reports original uncompressed batch bytes as the throughput denominator. There is no Rust/jolyne counterpart claimed for this row.

`payload_bytes` counts header+body excluding the length prefix for single packets, the complete uncompressed batch for batch operations, and uncompressed framed entries for compression operations. `bytes_per_op` is Go heap allocation volume, not wire volume; fractional `allocs_per_op` and `bytes_per_op` use the raw benchmark totals. Throughput uses decimal MB/s. Codec latency percentiles are null because Go's aggregate benchmark does not provide a per-operation distribution. Rust borrowed decoding may avoid copies/allocations that Go typed structures own; do not label this an ownership-equivalent comparison. Reused-buffer Go encoding likewise must not be presented as identical allocation policy to a freshly allocated Rust output.

## Raw cross-implementation batch cases (`batch`)

The independent raw batch loader always selects all four `set=batch` fixtures,
even when typed codec support excludes one. SHA-256, marker, packet count, exact
uncompressed re-encoding and each decoded packet's bytes are checked before
timing. `area=batch` operations `framing_encode`/`framing_decode` call public
`Encoder.Encode`/`Decoder.Decode` with compression disabled; no typed body
marshalling occurs. `deflate_encode`/`deflate_decode` and
`snappy_encode`/`snappy_decode` enable negotiated compression at threshold zero
and include framing, compression selector and compression/decompression.
They use the complete original batch length as throughput denominator.

Raw `compress`/`decompress` use public `FlateCompression`, input `batch[1:]`,
level 6, with the exact output-length limit. The pinned fork above uses
klauspost/compress v1.18.1 and pooled compressor/decompressor state. Rust's
separate `flate2-rust` rows use fresh miniz_oxide-backed state, not a jolyne
compression-only API; bedrock-net's combined DEFLATE uses libdeflate level 6.
Compressed bytes need not match across backends; decompressed bytes must.
Go's owned slices, jolyne's ID-parsed raw descriptors and bedrock-net's iterator
have different ownership/validation work and must not be described as identical
allocation contracts. The Go encoder reuses its output buffer.

Isolated `encrypt`/`decrypt` are unavailable: the pinned public package exposes
encryption only through Encoder/Decoder, while the checksum/cipher primitives
are private. Coverage records explain this omission. No copied crypto, fresh
key setup measurement, or combined framing operation is mislabeled as isolated
encryption. These additions do not change the dependency pins above.

Windows transport RTT and complete exchange intervals use QueryPerformanceCounter with one cached frequency, not `time.Now`/`time.Since`. Counter differences are converted before reporting; large absolute uptime does not multiply into nanosecond overflow. Timed client modes validate the clock at startup and log frequency and minimum observed positive increments to stderr; no silent coarse-clock fallback. Connection deadlines and timeout timers still use Go's standard runtime clocks. Per-message clocks include counter-read overhead just as Rust `Instant` does.

## Commands

From this directory:

```text
go build -o bench-compare-go.exe .
./bench-compare-go.exe codec
./bench-compare-go.exe batch
go test ./...
go test -run '^$' -bench BenchmarkCodec -benchmem
```

The binary can run from the repository root: its default corpus path is anchored to the source location recorded by Go. Set `BENCH_CORPUS` or pass `codec --corpus <directory>` for relocated binaries or builds using `-trimpath`.

## NetherNet reference adapter

`nethernet-micro --iterations 5000`, `nethernet-loopback --count 100`,
`nethernet-serve --address 127.0.0.1:19142 --count 100`, and
`nethernet-client --address 127.0.0.1:19142 --count 100` are measurement-only
commands. They use upstream public APIs, not copied protocol implementations.
The exact df-mc/go-nethernet pin is
`215e46422b5831d6ddc6146003617dc3f1ff7c26`
(`v1.0.25-0.20260928201420-215e46422b58`). The standalone Go module records all
checksums and transitive versions. Transport is Pion WebRTC
`v4.2.21-0.20260920133716-91bfc6c2039f`, ICE `v4.4.4`, DTLS `v3.1.9`,
SCTP `v1.11.3`, and datachannel `v1.6.3`.

Public micro coverage is `Signal.UnmarshalText` / `Signal.String` for
CONNECTREQUEST, CONNECTRESPONSE, CANDIDATEADD, and CONNECTERROR, plus
`discovery.Marshal` / `discovery.Unmarshal` for the actual encrypted,
HMAC-authenticated LAN MessagePacket. The shared fixture has sender 1,
recipient 2, and data `CONNECTERROR 42 2`; discovery payload bytes are the
encrypted wire length. Signal fixtures in `nethernetSignalFixtures` are shared
with the Rust adapters, including literal SDP CRLF, connection ID 42, and the
same host ICE candidate text. Signal parsing does not parse SDP or ICE internals.
Each operation receives 32 untimed warmups and exactly the configured iteration
count. Timing uses the existing validated QPC clock; allocation columns are null
because this fixed-iteration measurement does not separately instrument allocation.

Standalone framing encode/reassembly, malformed counts, oversize framing, and
NetherNet-specific ICE string formatting are private in the pinned upstream.
Consequently no framing rows for 32/512/4096/65536/1048576 or standalone
`ice_candidate` rows are fabricated. Unavailable coverage is emitted as stderr
JSON. Pion's different generic ICE API is not substituted. Real transport echoes
still exercise the actual public reliable `Conn.Write` / `Conn.ReadPacket` path.

`--address` is a **local TCP signaling endpoint**, not the WebRTC data socket.
Every size opens a fresh TCP signaling connection and fresh NetherNet connection.
One newline-delimited JSON string carries the complete reference Signal text;
JSON escaping preserves SDP newlines. The bridge assigns server network ID 1 and
client network ID 2 out of band. No cloud endpoint, external signaling, STUN, or
TURN is used. ICE is UDP4 with loopback-only candidates and nontrickle gathering
completed before SDP transmission. Anonymous client offers and identityless
server answers are accepted by the benchmark dialer. The Go listener retains
its required default self-signed server identity: returning nil from
`IssueServerIdentity` is not supported and panics in upstream `identity.sign`.
This adds identity issuance/signing to Go setup; Rust/Cinnabar local listeners
can omit identity. This setup asymmetry is not patched out of the reference.
These local compatibility choices are not production authentication recommendations.

Same-implementation loopback uses this same TCP bridge, rather than an in-memory
substitute, so its setup rows include TCP connect, API/transport initialization,
ICE gathering, DTLS/SCTP negotiation and dial completion. The server emits `READY`
before accepting four sessions. Sizes are 32/512/4096/65536; measured counts default
to 100/100/10/10 (`--count` sets the first two and `BENCH_SPLIT_COUNT` overrides
the last two). Each session first performs one untimed echo of the same full-size
payload (index modulo 251, first byte `0xfe`); every response is validated.
Echo rows include RTT percentiles and maximum. Setup is one sample per size.
Payload/sample allocation, readiness, shutdown, and percentile sorting are outside
echo timing. After validating its final echo, the client sends the reserved JSON
string `"BENCH-DONE"` and waits for the same marker from the server. The server
finishes its final echo write, waits for the client marker, then sends its marker.
Both keep RTC and signaling live throughout this bounded two-phase handshake;
the bridge handles markers separately from Signal parsing without cancellation.
Only afterward do they close RTC and TCP; signaling EOF is not an acknowledgement.

The bridge starts with a 4 KiB scanner buffer capped at 1 MiB per signaling record.
Application payload and latency buffers are allocated once per size. Upstream Go
uses an unbuffered completed-packet channel and dynamically accumulated reassembly,
not an adapter-owned packet pool. Its advertised SCTP maximum message size is
262144 bytes with a one-byte NetherNet fragment counter (262143 payload bytes);
the peer's advertised limit affects negotiated segmentation. This differs from
other stacks' segmentation/buffering and is not patched for artificial parity.
Socket, SCTP, and DTLS buffer sizes otherwise remain upstream defaults.
NetherNet public Conn deadlines are unsupported; whole-round timers close live
connections, and signaling cancellation unblocks negotiation. Standard runtime
clocks are used only for deadlines/timeouts, never benchmark durations.

Added tests cover signal fixture round trips, authenticated discovery corruption
rejection, multiline JSON bridge preservation, fixed sender attribution, bridge
serialization, idempotent unsubscribe, default split-message counts, and a real
65536-byte final echo followed by the explicit two-phase completion handshake.
