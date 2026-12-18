# The PDF helper's protocol, the parent's side (G2a)

file-viewer `p3-pdf-spike.md` §4 and §8 (G2). The parent reads whatever a
helper writes through `Decoder` (`crates/synaps-desktop/src/pdf_proto.rs`),
staged: the 5-byte header, the fixed part, then the payload its request
admits. A compromised helper controls every byte.

    cargo +nightly fuzz run --fuzz-dir fuzz/pdf_proto reply corpus-run corpus -- -max_len=8192

`fuzz_targets/reply.rs`: the input picks up to eight requests and a read
step; the rest is the helper's stream, read for each request in turn, whole,
a byte at a time and in steps. The oracle: no panic; no stage buffer beyond
what the request admits; a reply only within its request (identities, page,
sizes, flags, codes); the three reads agree. It also feeds the same bytes to the helper's side (`parse_hello`,
`parse_request`).

`corpus.py` writes the seeds in `corpus/` (well-formed sessions). A crash
found joins `corpus/`, with its fix.
