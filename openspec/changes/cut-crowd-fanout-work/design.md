# Design

## Context

Profiles of `crowd_bench` and `crowd_network_bench` with 500 players in sight of each other decide what is worth changing. Packets, their order and their ticks are fixed.

## Decisions

**When a network task looks at its queue.** A task that waits for every packet is woken again and again while the tick queues one packet for each viewer in turn. Waiting for the tick signal alone would wake it once, but a disconnect without a tick would stay unsent and a long tick could fill the queue. So the task takes the first packet at once and then looks again every 10 ms while packets keep coming. With 500 players the network threads worked 60 ms a tick without a wait, 43 with 2 or 5 ms and 33 with 10; 25 ms gained nothing more. A task that finds the server gone takes what waits before it closes: a queue that is let fill may hold a disconnect. It watches its inbound queue for that, as a silent client would not let it find out, and both steps share the time limit of a close.

**How a bar finds a waypoint.** An entity-keyed hash map is a small change but still jumps through memory for each of 250,000 pairs. A list in the order of the players is walked front to back. When the order changes, the waypoint that is found further on trades places with the one in its way, so the next tick finds it at once.

**Who owns the bytes of a batch.** Splitting the batch off the framing buffer saves a copy but shares the allocation: the next batch cannot use the rest while the transport holds it, and NetherNet, which puts a segment count in front, copies the whole payload because it is not alone. Copying the finished batch once into its own allocation, with a byte to spare, replaces both.

**What was tried and left out.** Keeping a shared packet off the cache line of its reference count made nothing faster. Sharing the join packets would save about half a millisecond of tick for each player that joins.

## Risks / Trade-offs

A packet queued outside a tick can wait 10 ms longer before it joins the batch, which leaves with the tick anyway. A connection keeps up to 1 MiB for each of its two buffers, as before. Batches that NetherNet splits into several segments are copied once more than before.
