# Design

## Context

A finished column needs the decorations of the 3x3 columns around it, and each of those the terrain of its own 3x3. Requests three columns apart share no decoration but still share terrain; five apart they share nothing.

## Decisions

Ask for three columns, not five. In a row of adjacent columns, a window of 64 has 22 requests three apart but only 13 five apart. With 10 workers and the same placement code, three gave 10% more columns per second. Preferring five and falling back to three gave no more than three alone. Neither did windows from 40 to 192 requests with 10 to 24 workers, so the window is one constant.

Compare only requests of the need at the front. The front of the queue is taken as soon as nothing beside it is in progress, and at most 24 other columns lie beside it, so it cannot wait forever.

Track settled cells of a vein in a bit per cell of its bounding box. A cell is settled when no rule matches its block, either from the start or after its replacement. A cell spared by the air exposure chance is not, because each sphere draws again for it.

## Risks / Trade-offs

Java-style generation takes locks over the terrain two columns around an origin, so requests three apart can still contend there. It then goes on with origins that are free. Its throughput was not measured. Veins of fewer than ten spheres cost about 0.1 microseconds more, for the allocation of the box.
