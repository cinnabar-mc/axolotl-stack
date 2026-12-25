# Design

One decision, recorded as [0078](../../../../docs/decisions/0078-bound-inbound-memory-by-decoded-size.md):
charge a packet's largest possible decoded size before decoding it, rather than queue raw
packets and decode them in the tick, or measure the size after decoding.
