use super::*;

fn render_rq() -> RenderReq {
    RenderReq { req: 7, doc: 3, gen_: 2, page: 1, scale: 2.0, box_w: 100, box_h: 50 }
}

/// Feeds `bytes` one read at a time, each at most `step` bytes.
fn decode(expect: Expect, bytes: &[u8], step: usize) -> Result<Option<Reply>, Violation> {
    let mut d = Decoder::new(expect);
    let mut at = 0;
    loop {
        let want = d.want();
        if want.is_empty() {
            return bad("asked for nothing before a reply");
        }
        if at == bytes.len() {
            return Ok(None);
        }
        let n = want.len().min(step).min(bytes.len() - at);
        want[..n].copy_from_slice(&bytes[at..at + n]);
        at += n;
        if let Some(r) = d.filled(n)? {
            assert_eq!(at, bytes.len(), "a reply complete before its last byte");
            return Ok(Some(r));
        }
    }
}

fn whole(expect: Expect, bytes: &[u8]) -> Result<Option<Reply>, Violation> {
    let a = decode(expect, bytes, usize::MAX);
    // Compared as printed: a NaN size reads the same, and isn't equal to itself.
    assert_eq!(format!("{a:?}"), format!("{:?}", decode(expect, bytes, 1)), "byte by byte reads the same");
    a
}

fn violation(expect: Expect, bytes: &[u8]) -> String {
    match whole(expect, bytes) {
        Err(Violation(v)) => v,
        other => panic!("not a violation: {other:?}"),
    }
}

fn hello() -> HelloReply {
    HelloReply { version: 1, engine: 1, landlock_abi: 0, caps: CAP_SECCOMP, fonts: 0, reserved: [0; 3], compat: COMPAT, filter: 9 }
}

#[test]
fn the_frames_are_byte_exact() {
    let fonts = [FontEntry { handle: 3, colls: 0b1111, face: 2, bytes: 1000 }];
    assert_eq!(hello_req(0, 1 << 30, &[]).len(), HEADER + 13);
    assert_eq!(hello_req(0, 1 << 30, &fonts).len(), HEADER + 13 + 12);
    assert_eq!(open_req(1, 2, 3, 4).len(), HEADER + 16);
    assert_eq!(render_req(&render_rq()).len(), HEADER + 24);
    assert_eq!(close_req(1, 2, 3).len(), HEADER + 12);
    assert_eq!(quit_req(), [0, 0, 0, 0, b'Q']);
    assert_eq!(hello_reply(&hello()).len(), HEADER + 28);
    // Revision 1's sums were wrong: Doc's fixed part is 20, Error 15.
    assert_eq!(doc_reply(1, 2, 3, 0, &[(1.0, 2.0)]).len(), HEADER + 20 + 8);
    assert_eq!(doc_reply(1, 2, 3, 0, &[(1.0, 2.0); 3]).len(), HEADER + 20 + 24);
    assert_eq!(error_reply(1, 2, 3, OP_OPEN, Code::Invalid).len(), HEADER + 15);
    assert_eq!(closed_reply(9).len(), HEADER + 4);
    let head = pixels_head(&render_rq(), 3, 2, 0);
    assert_eq!(head.len(), HEADER + 24);
    assert_eq!(u32_at(&head, 0) as usize, 24 + 3 * 2 * 4, "len counts the payload, not the header");
    assert_eq!(DOC_LEN_MAX, 80_020);
    // Little-endian, packed in order.
    assert_eq!(open_req(0x0102_0304, 5, 6, 7), [16, 0, 0, 0, b'O', 4, 3, 2, 1, 5, 0, 0, 0, 6, 0, 0, 0, 7, 0, 0, 0]);
    assert_eq!(header(K_CHUNK, 0x0001_0203), [3, 2, 1, 0, b'C']);
}

#[test]
fn hello_round_trips_and_refuses_what_it_must() {
    let fonts = vec![FontEntry { handle: 3, colls: 1, face: 0, bytes: 10 }, FontEntry { handle: 4, colls: 0b1110, face: 2, bytes: 20 }];
    let f = hello_req(ASK_SECCOMP | ASK_NPROC, 384 << 20, &fonts);
    assert_eq!(f[4], K_HELLO);
    let h = parse_hello(&f[HEADER..]).unwrap();
    assert_eq!(h, HelloReq { flags: ASK_SECCOMP | ASK_NPROC, helper_bytes: 384 << 20, fonts });
    assert!(parse_hello(&hello_req(0, HELPER_BYTES_MIN, &[])[HEADER..]).is_ok());
    assert!(parse_hello(&hello_req(0, HELPER_BYTES_MAX, &[])[HEADER..]).is_ok());

    let bad_hello = |mutate: &dyn Fn(&mut Vec<u8>)| {
        let mut p = hello_req(0, 384 << 20, &[FontEntry { handle: 3, colls: 1, face: 0, bytes: 10 }])[HEADER..].to_vec();
        mutate(&mut p);
        parse_hello(&p)
    };
    assert!(bad_hello(&|_| {}).is_ok());
    assert_eq!(bad_hello(&|p| p.truncate(12)), Err("short Hello"));
    assert_eq!(bad_hello(&|p| p[0] = 2), Err("version"));
    assert_eq!(bad_hello(&|p| p[2] = 8), Err("unknown Hello flag"));
    assert_eq!(bad_hello(&|p| p[4..12].copy_from_slice(&(HELPER_BYTES_MIN - 1).to_le_bytes())), Err("helper bytes"));
    assert_eq!(bad_hello(&|p| p[4..12].copy_from_slice(&(HELPER_BYTES_MAX + 1).to_le_bytes())), Err("helper bytes"));
    assert_eq!(bad_hello(&|p| p[12] = 2), Err("font entries"));
    assert_eq!(bad_hello(&|p| p.push(0)), Err("font entries"));
    assert_eq!(bad_hello(&|p| p[12] = 5), Err("font entries"));
    assert_eq!(bad_hello(&|p| p[13] = 2), Err("font entry"), "a handle below 3");
    assert_eq!(bad_hello(&|p| p[16] = 0x80), Err("font entry"), "a handle past i32");
    assert_eq!(bad_hello(&|p| p[17] = 0), Err("font entry"), "no collection");
    assert_eq!(bad_hello(&|p| p[17] = 0x10), Err("font entry"), "an unknown collection");
    assert_eq!(bad_hello(&|p| p[18] = 1), Err("font entry"), "the reserved byte");
    assert_eq!(bad_hello(&|p| p[21..25].copy_from_slice(&[0; 4])), Err("font entry"), "no bytes");

    // The edges, accepted: four fonts, the largest handle, every collection.
    let edge = FontEntry { handle: i32::MAX as u32, colls: 0b1111, face: 0, bytes: 10 };
    let four = parse_hello(&hello_req(0, 384 << 20, &[edge; 4])[HEADER..]).unwrap();
    assert_eq!(four.fonts, vec![edge; 4]);
    // Five, at a length that adds up: still refused.
    assert_eq!(parse_hello(&hello_req(0, 384 << 20, &[edge; 5])[HEADER..]), Err("font entries"));
}

/// The bits on the wire are §4.1's and §4.4's, by number: both ends and
/// any other implementation read the same ones.
#[test]
fn the_bits_are_the_spec_s() {
    assert_eq!((ASK_LANDLOCK, ASK_SECCOMP, ASK_NPROC, ASK_KNOWN), (1, 2, 4, 7));
    assert_eq!(
        [CAP_LANDLOCK_FS, CAP_LANDLOCK_TCP, CAP_LANDLOCK_SCOPES, CAP_NO_NEW_PRIVS, CAP_SECCOMP, CAP_NPROC, CAPS_KNOWN],
        [1, 2, 4, 8, 16, 32, 63]
    );
    assert_eq!([D_XFA, D_XFA_DYNAMIC, D_NEED_APPEARANCES, D_KNOWN], [1, 2, 4, 7]);
    let p = [
        P_CJK_JAPAN1,
        P_CJK_GB1,
        P_CJK_CNS1,
        P_CJK_KOREA1,
        P_CID_UNRESOLVED,
        P_FONT_FAILED,
        P_IMAGE_FAILED,
        P_ANNOT_NOT_DRAWN,
        P_ANNOT_UNRESOLVED,
        P_FONT_SUBSTITUTED,
    ];
    assert_eq!(p, std::array::from_fn(|i| 1 << i));
    assert_eq!(P_KNOWN, 0x3ff);
    assert_eq!((CHUNK, DOC_MAX, PAGES_MAX, DOCS_OPEN, FONTS_MAX), (1 << 20, 64 << 20, 10_000, 2, 4));
    assert_eq!((HELPER_BYTES_MIN, HELPER_BYTES_MAX), (16 << 20, 2 << 30));
}

#[test]
fn requests_parse_only_at_their_lengths() {
    let p = |f: Vec<u8>| parse_request(f[4], &f[HEADER..]);
    assert_eq!(p(open_req(1, 2, 3, 4)), Ok(Request::Open { req: 1, doc: 2, gen_: 3, len: 4 }));
    assert_eq!(p(open_req(1, 2, 3, DOC_MAX)), Ok(Request::Open { req: 1, doc: 2, gen_: 3, len: DOC_MAX }));
    assert_eq!(p(open_req(1, 2, 3, 0)), Err("Open length"));
    assert_eq!(p(open_req(1, 2, 3, DOC_MAX + 1)), Err("Open length"));
    assert_eq!(p(render_req(&render_rq())), Ok(Request::Render(render_rq())));
    assert_eq!(p(close_req(1, 2, 3)), Ok(Request::Close { req: 1, doc: 2, gen_: 3 }));
    assert_eq!(p(quit_req()), Ok(Request::Quit));
    assert_eq!(parse_request(K_QUIT, &[0]), Err("request kind or length"));
    assert_eq!(parse_request(K_OPEN, &[0; 15]), Err("request kind or length"));
    assert_eq!(parse_request(K_RENDER, &[0; 25]), Err("request kind or length"));
    assert_eq!(parse_request(K_CLOSE, &[0; 11]), Err("request kind or length"));
    assert_eq!(parse_request(K_HELLO, &[0; 13]), Err("request kind or length"), "Hello only once");
    assert_eq!(ready_len(K_OPEN), Some(16));
    assert_eq!(ready_len(K_RENDER), Some(24));
    assert_eq!(ready_len(K_CLOSE), Some(12));
    assert_eq!(ready_len(K_QUIT), Some(0));
    assert_eq!(ready_len(K_CHUNK), None, "a chunk only after an Open");
    assert_eq!(ready_len(K_HELLO), None);
}

#[test]
fn chunks_cover_the_length_exactly() {
    assert_eq!((chunks(1), chunk_len(1, 0)), (1, 1));
    assert_eq!((chunks(CHUNK as u32), chunk_len(CHUNK as u32, 0)), (1, CHUNK));
    let n = CHUNK as u32 + 1;
    assert_eq!((chunks(n), chunk_len(n, 0), chunk_len(n, 1)), (2, CHUNK, 1));
    assert_eq!(chunks(DOC_MAX), 64);
    assert_eq!(chunk_len(DOC_MAX, 63), CHUNK);
}

#[test]
fn render_arguments_have_bounds() {
    let ok = |f: &dyn Fn(&mut RenderReq)| {
        let mut r = render_rq();
        f(&mut r);
        render_args_ok(&r)
    };
    assert!(ok(&|_| {}));
    assert!(ok(&|r| r.scale = SCALE_MAX));
    assert!(!ok(&|r| r.scale = SCALE_MAX * 1.001));
    assert!(!ok(&|r| r.scale = 0.0));
    assert!(!ok(&|r| r.scale = -1.0));
    assert!(!ok(&|r| r.scale = f32::NAN));
    assert!(!ok(&|r| r.scale = f32::INFINITY));
    assert!(ok(&|r| r.box_w = 1));
    assert!(ok(&|r| r.box_w = BOX_MAX));
    assert!(!ok(&|r| r.box_w = 0));
    assert!(!ok(&|r| r.box_w = BOX_MAX + 1));
    assert!(ok(&|r| r.box_h = BOX_MAX));
    assert!(!ok(&|r| r.box_h = 0));
    assert!(!ok(&|r| r.box_h = BOX_MAX + 1));
}

#[test]
fn error_codes_belong_to_their_operation() {
    for v in 1..=6 {
        assert!(Code::for_op(OP_OPEN, v).is_some(), "{v}");
        assert_eq!(Code::for_op(OP_RENDER, v), None, "{v}");
    }
    for v in 7..=10 {
        assert!(Code::for_op(OP_RENDER, v).is_some(), "{v}");
        assert_eq!(Code::for_op(OP_OPEN, v), None, "{v}");
    }
    for v in [0, 11, u16::MAX] {
        assert_eq!(Code::for_op(OP_OPEN, v), None);
        assert_eq!(Code::for_op(OP_RENDER, v), None);
    }
    assert_eq!(Code::for_op(3, 1), None);
    for (v, c) in [
        (1, Code::Invalid),
        (2, Code::Password),
        (3, Code::Encryption),
        (4, Code::EncryptionUnsupported),
        (5, Code::NoPages),
        (6, Code::TooManyPages),
    ] {
        assert_eq!(Code::for_op(OP_OPEN, v), Some(c));
        assert_eq!(c as u16, v);
    }
    for (v, c) in [(7, Code::NotOpen), (8, Code::NoSuchPage), (9, Code::EmptyRaster), (10, Code::BadRequest)] {
        assert_eq!(Code::for_op(OP_RENDER, v), Some(c));
        assert_eq!(c as u16, v);
    }
}

#[test]
fn every_reply_decodes_in_one_read_or_byte_by_byte() {
    assert_eq!(whole(Expect::Hello, &hello_reply(&hello())), Ok(Some(Reply::Hello(hello()))));
    let open = Expect::Open { req: 4, doc: 3, gen_: 2 };
    let sizes = vec![(612.0, 792.0), (PAGE_PT_MAX, 1.0)];
    assert_eq!(
        whole(open, &doc_reply(4, 3, 2, D_XFA | D_NEED_APPEARANCES, &sizes)),
        Ok(Some(Reply::Doc { flags: D_XFA | D_NEED_APPEARANCES, sizes, refused: None }))
    );
    assert_eq!(whole(open, &error_reply(4, 3, 2, OP_OPEN, Code::Password)), Ok(Some(Reply::Error(Code::Password))));
    let r = render_rq();
    let mut px = pixels_head(&r, 2, 1, P_FONT_SUBSTITUTED | P_CJK_KOREA1);
    px.extend_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(
        whole(Expect::Render(r), &px),
        Ok(Some(Reply::Pixels { w: 2, h: 1, flags: P_FONT_SUBSTITUTED | P_CJK_KOREA1, rgba: vec![1, 2, 3, 4, 5, 6, 7, 8] }))
    );
    let mut full = pixels_head(&r, r.box_w, r.box_h, P_KNOWN);
    full.resize(full.len() + 4 * 100 * 50, 255);
    assert!(matches!(whole(Expect::Render(r), &full), Ok(Some(Reply::Pixels { w: 100, h: 50, .. }))), "the whole box");
    assert_eq!(whole(Expect::Render(r), &error_reply(7, 3, 2, OP_RENDER, Code::NotOpen)), Ok(Some(Reply::Error(Code::NotOpen))));
    assert_eq!(whole(Expect::Close { req: 9 }, &closed_reply(9)), Ok(Some(Reply::Closed)));
}

#[test]
fn the_reader_never_asks_past_what_it_accepted() {
    let r = render_rq();
    let mut d = Decoder::new(Expect::Render(r));
    assert_eq!(d.want().len(), HEADER);
    let px = {
        let mut p = pixels_head(&r, 3, 2, 0);
        p.extend_from_slice(&[9; 24]);
        p
    };
    d.want().copy_from_slice(&px[..HEADER]);
    assert_eq!(d.filled(HEADER), Ok(None));
    assert_eq!(d.want().len(), PIXELS_FIXED, "the fixed part, not the payload");
    d.want().copy_from_slice(&px[HEADER..HEADER + PIXELS_FIXED]);
    assert_eq!(d.filled(PIXELS_FIXED), Ok(None));
    assert_eq!(d.want().len(), 24, "w × h × 4 once the fixed part checks");
    d.want()[..10].copy_from_slice(&px[HEADER + PIXELS_FIXED..HEADER + PIXELS_FIXED + 10]);
    assert_eq!(d.filled(10), Ok(None));
    assert_eq!(d.want().len(), 14);
    d.want().copy_from_slice(&px[HEADER + PIXELS_FIXED + 10..]);
    assert!(matches!(d.filled(14), Ok(Some(Reply::Pixels { .. }))));
    assert!(d.want().is_empty(), "nothing past the reply");
    assert!(d.filled(0).is_err(), "and nothing more is accepted");

    let mut d = Decoder::new(Expect::Open { req: 1, doc: 1, gen_: 1 });
    let doc = doc_reply(1, 1, 1, 0, &[(1.0, 1.0); 5]);
    d.want().copy_from_slice(&doc[..HEADER]);
    assert_eq!(d.filled(HEADER), Ok(None));
    assert_eq!(d.want().len(), DOC_FIXED);
    d.want().copy_from_slice(&doc[HEADER..HEADER + DOC_FIXED]);
    assert_eq!(d.filled(DOC_FIXED), Ok(None));
    assert_eq!(d.want().len(), 40);
}

#[test]
fn a_wrong_kind_or_length_is_refused_from_the_header() {
    let open = Expect::Open { req: 1, doc: 1, gen_: 1 };
    let r = render_rq();
    let head = |k: u8, len: u32| header(k, len as usize).to_vec();
    assert!(violation(open, &head(b'z', 0)).contains("not allowed"));
    assert!(violation(open, &head(K_PIXELS, 28)).contains("not allowed"));
    assert!(violation(open, &head(K_HELLO_R, 28)).contains("not allowed"));
    assert!(violation(open, &head(K_CLOSED, 4)).contains("not allowed"));
    assert!(violation(Expect::Render(r), &head(K_DOC, 28)).contains("not allowed"));
    assert!(violation(Expect::Close { req: 1 }, &head(K_ERROR, 15)).contains("not allowed"));
    assert!(violation(Expect::Hello, &head(K_DOC, 28)).contains("not allowed"));
    let mut big = header(K_DOC, 0).to_vec();
    big[..4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(violation(open, &big).contains("outside"), "4 GiB");
    assert!(violation(open, &head(K_DOC, 20)).contains("outside"), "a Doc with no pages");
    assert!(violation(open, &head(K_DOC, 27)).contains("outside"));
    assert!(violation(open, &head(K_DOC, DOC_LEN_MAX as u32 + 1)).contains("outside"));
    assert!(violation(Expect::Render(r), &head(K_PIXELS, 24)).contains("outside"), "0 wide");
    assert!(violation(Expect::Render(r), &head(K_PIXELS, 27)).contains("outside"));
    assert!(violation(Expect::Render(r), &head(K_PIXELS, 24 + 4 * 100 * 50 + 1)).contains("outside"), "over the box");
    assert!(violation(open, &head(K_ERROR, 14)).contains("outside"));
    assert!(violation(open, &head(K_ERROR, 16)).contains("outside"));
    assert!(violation(Expect::Hello, &head(K_HELLO_R, 27)).contains("outside"));
    assert!(violation(Expect::Hello, &head(K_HELLO_R, 29)).contains("outside"));
    assert!(violation(Expect::Close { req: 1 }, &head(K_CLOSED, 5)).contains("outside"));
    // The bounds themselves pass the header.
    for (e, k, len) in [
        (open, K_DOC, 28),
        (open, K_DOC, DOC_LEN_MAX as u32),
        (Expect::Render(r), K_PIXELS, 28),
        (Expect::Render(r), K_PIXELS, 24 + 4 * 5000),
    ] {
        assert_eq!(whole(e, &head(k, len)), Ok(None), "{} {len}", k as char);
    }
}

#[test]
fn identities_must_be_the_request_s() {
    let open = Expect::Open { req: 4, doc: 3, gen_: 2 };
    assert!(violation(open, &doc_reply(5, 3, 2, 0, &[(1.0, 1.0)])).contains("for (5, 3, 2)"), "stale req");
    assert!(violation(open, &doc_reply(4, 9, 2, 0, &[(1.0, 1.0)])).contains("for (4, 9, 2)"));
    assert!(violation(open, &doc_reply(4, 3, 1, 0, &[(1.0, 1.0)])).contains("for (4, 3, 1)"));
    assert!(violation(open, &error_reply(3, 3, 2, OP_OPEN, Code::Invalid)).contains("for (3, 3, 2)"));
    let r = render_rq();
    let px = |rq: RenderReq| {
        let mut p = pixels_head(&rq, 1, 1, 0);
        p.extend_from_slice(&[0; 4]);
        p
    };
    assert!(violation(Expect::Render(r), &px(RenderReq { req: 8, ..r })).contains("for (8, 3, 2)"));
    assert!(violation(Expect::Render(r), &px(RenderReq { doc: 4, ..r })).contains("for (7, 4, 2)"));
    assert!(violation(Expect::Render(r), &px(RenderReq { gen_: 3, ..r })).contains("for (7, 3, 3)"));
    assert!(violation(Expect::Render(r), &px(RenderReq { page: 2, ..r })).contains("page 2"));
    assert!(violation(Expect::Render(r), &error_reply(7, 3, 9, OP_RENDER, Code::NotOpen)).contains("for (7, 3, 9)"));
    assert!(violation(Expect::Close { req: 9 }, &closed_reply(8)).contains("closed for 8"));
}

#[test]
fn the_fixed_part_must_add_up() {
    let open = Expect::Open { req: 1, doc: 1, gen_: 1 };
    // pages says 2, the length says 1.
    let mut d = doc_reply(1, 1, 1, 0, &[(1.0, 1.0)]);
    d[HEADER + 12..HEADER + 16].copy_from_slice(&2u32.to_le_bytes());
    assert!(violation(open, &d).contains("2 pages in 28 B"));
    let mut d = doc_reply(1, 1, 1, 0, &[(1.0, 1.0)]);
    d[HEADER + 12..HEADER + 16].copy_from_slice(&0u32.to_le_bytes());
    assert!(violation(open, &d).contains("0 pages"));
    let mut d = doc_reply(1, 1, 1, 0, &[(1.0, 1.0)]);
    d[HEADER + 12..HEADER + 16].copy_from_slice(&(PAGES_MAX + 1).to_le_bytes());
    assert!(violation(open, &d).contains("pages"));
    assert!(violation(open, &doc_reply(1, 1, 1, D_KNOWN + 1, &[(1.0, 1.0)])).contains("doc flags"));

    let r = render_rq();
    let px = |w: u16, h: u16, flags: u32, body: usize| {
        let mut p = pixels_head(&r, w, h, flags);
        p[..4].copy_from_slice(&((24 + body) as u32).to_le_bytes());
        p.extend(std::iter::repeat_n(0, body));
        p
    };
    assert!(violation(Expect::Render(r), &px(101, 1, 0, 404)).contains("outside the 100x50 box"), "wider than the box");
    assert!(violation(Expect::Render(r), &px(1, 51, 0, 204)).contains("outside"));
    assert!(violation(Expect::Render(r), &px(0, 1, 0, 4)).contains("outside"));
    assert!(violation(Expect::Render(r), &px(1, 0, 0, 4)).contains("outside"));
    assert!(violation(Expect::Render(r), &px(2, 2, 0, 12)).contains("2x2 in 36 B"), "w × h × 4 is the payload");
    assert!(violation(Expect::Render(r), &px(1, 1, P_KNOWN + 1, 4)).contains("pixel flags"));
    let mut e = error_reply(7, 3, 2, OP_RENDER, Code::NotOpen);
    e[HEADER + 12] = OP_OPEN;
    assert!(violation(Expect::Render(r), &e).contains("op 1"));
    let mut e = error_reply(7, 3, 2, OP_RENDER, Code::NotOpen);
    e[HEADER + 13..].copy_from_slice(&11u16.to_le_bytes());
    assert!(violation(Expect::Render(r), &e).contains("code 11"));
    let mut e = error_reply(1, 1, 1, OP_OPEN, Code::Invalid);
    e[HEADER + 13..].copy_from_slice(&7u16.to_le_bytes());
    assert!(violation(open, &e).contains("code 7"), "not_open is a Render answer");
}

#[test]
fn a_bad_page_size_refuses_the_document_not_the_helper() {
    let open = Expect::Open { req: 1, doc: 1, gen_: 1 };
    for (i, bad) in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -1.0, PAGE_PT_MAX * 1.0001, -0.0].into_iter().enumerate() {
        for sizes in [vec![(612.0, 792.0), (bad, 792.0), (1.0, 1.0)], vec![(612.0, 792.0), (612.0, bad), (bad, bad)]] {
            match whole(open, &doc_reply(1, 1, 1, 0, &sizes)) {
                Ok(Some(Reply::Doc { refused, sizes: got, .. })) => {
                    assert_eq!(refused, Some(1), "case {i}");
                    assert_eq!(got.len(), 3);
                }
                other => panic!("case {i}: {other:?}"),
            }
        }
    }
    let edge = [(PAGE_PT_MAX, PAGE_PT_MAX), (f32::MIN_POSITIVE, 1.0)];
    assert!(matches!(whole(open, &doc_reply(1, 1, 1, 0, &edge)), Ok(Some(Reply::Doc { refused: None, .. }))));
}

#[test]
fn the_hash_and_the_build_are_fixed() {
    assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
    assert_eq!(fnv1a64(b"foobar"), 0x8594_4171_f739_67e8);
    assert_eq!(COMPAT, fnv1a64(concat!("synaps-desktop ", env!("CARGO_PKG_VERSION"), "; hayro 0.10.0; pdf protocol 1").as_bytes()));
}

#[test]
fn reads_of_mixed_sizes_agree() {
    let open = Expect::Open { req: 4, doc: 3, gen_: 2 };
    let sizes: Vec<(f32, f32)> = (0..300).map(|i| (100.0 + i as f32, 200.0)).collect();
    let bytes = doc_reply(4, 3, 2, 0, &sizes);
    let want = decode(open, &bytes, usize::MAX);
    for step in [1, 2, 3, 5, 7, 8, 13, 64, 1000] {
        assert_eq!(decode(open, &bytes, step), want, "step {step}");
    }
    assert_eq!(decode(open, &bytes[..bytes.len() - 1], 7), Ok(None), "incomplete is not done");
}
