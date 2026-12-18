//! G2(a), the parent's side of the PDF helper's protocol (file-viewer
//! `p3-pdf-spike.md` §4, §8): a helper's bytes, arbitrary, read by the
//! parent's staged reader (`crates/synaps-desktop/src/pdf_proto.rs`,
//! `Decoder`) for a run of requests, the stream carried from one reply to
//! the next as the pipe carries it. The input's head picks the requests and
//! the read sizes; the rest is what the helper wrote.
//!
//! The oracle: no panic; no stage buffer past what its request admits (5,
//! the fixed part, then at most 80,000 B for a Doc's sizes or the box's
//! `w × h × 4` for Pixels); a reply only within its request (identities,
//! page, sizes, flags, codes); the same result read in one piece or a byte
//! at a time. Also the helper's side:
//! Hello and every request parsed from the same bytes never panic.
#![no_main]

use libfuzzer_sys::fuzz_target;

#[path = "../../../crates/synaps-desktop/src/pdf_proto.rs"]
#[allow(dead_code)]
mod pdf_proto;

use pdf_proto::*;

fn expect(b: &[u8]) -> Expect {
    let w = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) % 4;
    match b[0] % 4 {
        0 => Expect::Hello,
        1 => Expect::Open { req: w(1), doc: w(5), gen_: w(9) },
        2 => Expect::Render(RenderReq {
            req: w(1),
            doc: w(5),
            gen_: w(9),
            page: w(13),
            scale: 1.0,
            // Small boxes so whole Pixels replies fit an input.
            box_w: 1 + (b[17] % 16) as u16,
            box_h: 1 + (b[18] % 16) as u16,
        }),
        _ => Expect::Close { req: w(1) },
    }
}

fn cap(e: &Expect) -> usize {
    match e {
        Expect::Hello => HELLO_R_LEN,
        Expect::Open { .. } => DOC_LEN_MAX - DOC_FIXED,
        Expect::Render(r) => 4 * r.box_w as usize * r.box_h as usize,
        Expect::Close { .. } => CLOSED_LEN,
    }
    .max(PIXELS_FIXED)
}

fn check(e: &Expect, r: &Reply) {
    match (e, r) {
        (Expect::Hello, Reply::Hello(_)) | (Expect::Close { .. }, Reply::Closed) => {}
        (Expect::Open { .. }, Reply::Doc { flags, sizes, refused }) => {
            assert!((1..=PAGES_MAX as usize).contains(&sizes.len()));
            assert_eq!(flags & !D_KNOWN, 0);
            let ok = |v: f32| v.is_finite() && v > 0.0 && v <= PAGE_PT_MAX;
            let first_bad = sizes.iter().position(|&(w, h)| !(ok(w) && ok(h)));
            assert_eq!(*refused, first_bad.map(|i| i as u32));
        }
        (Expect::Render(rq), Reply::Pixels { w, h, flags, rgba }) => {
            assert!((1..=rq.box_w).contains(w) && (1..=rq.box_h).contains(h));
            assert_eq!(rgba.len(), 4 * *w as usize * *h as usize);
            assert_eq!(flags & !P_KNOWN, 0);
        }
        (Expect::Open { .. }, Reply::Error(c)) => assert!((*c as u16) <= 6),
        (Expect::Render(_), Reply::Error(c)) => assert!((7..=10).contains(&(*c as u16))),
        _ => panic!("{r:?} for {e:?}"),
    }
}

/// The identities in the frame's bytes are the request's.
fn check_ids(e: &Expect, r: &Reply, frame: &[u8]) {
    let w = |i: usize| u32_at(frame, HEADER + i);
    let (req, doc, gen_, page) = match e {
        Expect::Hello => return,
        Expect::Close { req } => return assert_eq!(w(0), *req),
        Expect::Open { req, doc, gen_ } => (*req, *doc, *gen_, None),
        Expect::Render(rq) => (rq.req, rq.doc, rq.gen_, Some(rq.page)),
    };
    assert_eq!((w(0), w(4), w(8)), (req, doc, gen_), "{r:?}");
    if let (Some(p), Reply::Pixels { .. }) = (page, r) {
        assert_eq!(w(12), p);
    }
}

/// Reads `stream` for `expects` in turn, each read at most `step` bytes.
/// The replies, then the violation that ended it, if one did.
fn run(expects: &[Expect], stream: &[u8], step: usize) -> (Vec<Reply>, Option<Violation>) {
    let mut at = 0;
    let mut out = Vec::new();
    for e in expects {
        let start = at;
        let mut d = Decoder::new(*e);
        loop {
            let want = d.want();
            assert!(!want.is_empty(), "a reader that asks for nothing before its reply");
            assert!(want.len() <= cap(e), "a stage buffer of {} for {e:?}", want.len());
            if at == stream.len() {
                return (out, None);
            }
            let n = want.len().min(step).min(stream.len() - at);
            want[..n].copy_from_slice(&stream[at..at + n]);
            at += n;
            match d.filled(n) {
                Ok(None) => {}
                Ok(Some(r)) => {
                    check(e, &r);
                    check_ids(e, &r, &stream[start..at]);
                    assert!(d.want().is_empty());
                    out.push(r);
                    break;
                }
                Err(v) => return (out, Some(v)),
            }
        }
    }
    (out, None)
}

fuzz_target!(|data: &[u8]| {
    // The helper's side: never a panic, whatever arrives.
    let _ = parse_hello(data);
    for k in [K_OPEN, K_RENDER, K_CLOSE, K_QUIT, K_HELLO, K_CHUNK, 0] {
        if let Ok(Request::Render(r)) = parse_request(k, data) {
            let _ = render_args_ok(&r);
        }
    }

    if data.len() < 2 {
        return;
    }
    let n = 1 + (data[0] % 8) as usize;
    let step = 1 + data[1] as usize % 64;
    let head = 2 + 19 * n;
    if data.len() < head {
        return;
    }
    let expects: Vec<Expect> = (0..n).map(|i| expect(&data[2 + 19 * i..2 + 19 * (i + 1)])).collect();
    let stream = &data[head..];
    let a = run(&expects, stream, usize::MAX);
    let b = run(&expects, stream, 1);
    let c = run(&expects, stream, step);
    // Compared as printed: a NaN size reads the same, and isn't equal to itself.
    let (a, b, c) = (format!("{a:?}"), format!("{b:?}"), format!("{c:?}"));
    assert_eq!(a, b, "read whole and byte by byte");
    assert_eq!(a, c, "read in steps of {step}");
});
