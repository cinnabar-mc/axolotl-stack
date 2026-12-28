# Design

Keep the existing negotiation, threshold, codecs and storage formats. Level zero uses Jolyne’s existing uncompressed marker while keeping the advertised algorithm. Keep explicit Deflate levels meaningful in the load benchmark.

Snappy may send more bytes. Operators can select `zlib` for raw DEFLATE.
