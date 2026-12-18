//! Retained output's framing (`retained-output.md` §3, O1a's evidence 1–2)
//! against the daemon's own pipeline: `tests/fixtures/retained/` holds what
//! SynapsCLI `013d1c47`'s stream loop sent for one real call per case, live
//! and in history, byte for byte (`README.md` there says how they were
//! made). Each is pinned by its SHA-256, then parsed as its lane.

use std::path::PathBuf;

use sha2::{Digest, Sha256};
use synaps_client::transcript::framing::{BASH_STOPPED, Cut, Extent, FRAMING_SCAN_MAX, Framing, HeadTail, Lane, Scope, TRUNCATED, parse};

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/retained")
}

/// A fixture's text, checked against the manifest's SHA-256 and size.
fn fixture(name: &str) -> String {
    let manifest = std::fs::read_to_string(dir().join("MANIFEST")).expect("MANIFEST");
    let line = manifest.lines().find(|l| l.split('\t').next() == Some(name)).unwrap_or_else(|| panic!("{name} not in MANIFEST"));
    let [_, sha, bytes]: [&str; 3] = line.split('\t').collect::<Vec<_>>().try_into().expect("name\tsha256\tbytes");
    let text = std::fs::read_to_string(dir().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    assert_eq!(text.len().to_string(), bytes, "{name}: size");
    assert_eq!(format!("{:x}", Sha256::digest(text.as_bytes())), sha, "{name}: SHA-256");
    text
}

fn cut(kept: usize, of: usize, scope: Scope) -> Framing {
    Framing { extent: Extent::Cut(Cut { kept, of, scope }), stopped: None }
}

fn just(extent: Extent) -> Framing {
    Framing { extent, stopped: None }
}

/// The legacy marker's length for `n` and `m`, as the daemon writes it.
fn truncated_len(n: usize, m: usize) -> usize {
    format!("{}{n}{}{m}{}", TRUNCATED.0, TRUNCATED.1, TRUNCATED.2).len()
}

/// Every fixture and the framing its lane must read.
fn expected() -> Vec<(&'static str, Lane, Framing)> {
    use Lane::{History, Journal, Live};
    use Scope::{AfterHook, HistoryCutInput, Preview};
    let bash = 262_144 + BASH_STOPPED.0.len() + "262144".len() + BASH_STOPPED.1.len();
    let mb = 29_999 + truncated_len(60_001, 29_999);
    let clamped = 30_000 + truncated_len(1_048_576, 30_000);
    let wide = 300_000 + truncated_len(1_048_576, 300_000);
    let inner = 262_124 + truncated_len(300_000, 262_124);
    vec![
        ("plain_cut.live.txt", Live, cut(30_000, 50_000, AfterHook)),
        // History's second cut counts the first's text: 30,000 + its marker.
        ("plain_cut.history.txt", History, cut(30_000, 30_000 + truncated_len(50_000, 30_000), HistoryCutInput)),
        ("plain_cut_multibyte.live.txt", Live, cut(29_999, 60_001, AfterHook)),
        // The first cut stopped short at a char boundary: the second keeps
        // the first marker's opening LF.
        ("plain_cut_multibyte.history.txt", History, cut(30_000, mb, HistoryCutInput)),
        ("preview_only.live.txt", Live, cut(262_144, 300_000, Preview)),
        // The journal cuts what it got, the live preview (262,198 B).
        ("preview_only.journal.txt", Journal, cut(65_536, 262_198, Scope::Journal)),
        ("preview_only.history.txt", History, just(Extent::Unknown)),
        // The preview ends inside the inner marker: the preview still
        // frames it, the fragment before it is kept as received.
        ("preview_cuts_inner.live.txt", Live, cut(262_144, inner, Preview)),
        ("preview_cuts_inner.history.txt", History, cut(262_124, inner, HistoryCutInput)),
        ("preview_cuts_inner.journal.txt", Journal, cut(65_536, 262_198, Scope::Journal)),
        ("stream_cut.live.txt", Live, cut(30_000, 50_000, AfterHook)),
        // The delta lane's prefix: cut with no marker.
        ("stream_cut.history.txt", History, just(Extent::Unknown)),
        ("spill_failed_no_delta.live.txt", Live, cut(30_000, 50_000, AfterHook)),
        ("spill_failed_no_delta.history.txt", History, cut(30_000, 30_000 + truncated_len(50_000, 30_000), HistoryCutInput)),
        ("spill_failed_delta.live.txt", Live, cut(30_000, 50_000, AfterHook)),
        ("spill_failed_delta.history.txt", History, just(Extent::Unknown)),
        ("hook_small.live.txt", Live, just(Extent::NoneRecognised)),
        ("hook_small.history.txt", History, just(Extent::Unknown)),
        // Clamped to 1 MiB, silently; the inner cut then marks it.
        ("hook_clamped.live.txt", Live, cut(30_000, 1_048_576, AfterHook)),
        ("hook_clamped.history.txt", History, cut(30_000, clamped, HistoryCutInput)),
        ("hook_clamped_wide.live.txt", Live, cut(262_144, wide, Preview)),
        ("hook_clamped_wide.history.txt", History, cut(300_000, wide, HistoryCutInput)),
        ("hook_clamped_wide.journal.txt", Journal, cut(65_536, 262_198, Scope::Journal)),
        ("cancel_bare.live.txt", Live, just(Extent::NoneRecognised)),
        ("cancel_bare.history.txt", History, just(Extent::Unknown)),
        // A canceled call's live final is the phrase alone.
        ("cancel_started.live.txt", Live, just(Extent::NoneRecognised)),
        ("cancel_started.history.txt", History, just(Extent::Unknown)),
        ("cancel_partial.live.txt", Live, just(Extent::NoneRecognised)),
        ("cancel_partial.history.txt", History, just(Extent::Unknown)),
        ("bash_limit.live.txt", Live, cut(30_000, bash, AfterHook)),
        // Its delta lane: the 16 KiB bash streams, then its notice.
        ("bash_limit.history.txt", History, Framing { extent: Extent::Unknown, stopped: Some(262_144) }),
        ("bash_limit_spilled.live.txt", Live, cut(30_000, bash, AfterHook)),
        (
            "bash_limit_spilled.history.txt",
            History,
            Framing {
                extent: Extent::HeadTail(HeadTail { of: bash, lines: 5_828, omitted: 92..=5_762, spill_cap: None }),
                stopped: Some(262_144),
            },
        ),
        ("virtualised.live.txt", Live, cut(30_000, 44_938, AfterHook)),
        (
            "virtualised.history.txt",
            History,
            just(Extent::HeadTail(HeadTail { of: 44_938, lines: 450, omitted: 41..=419, spill_cap: None })),
        ),
        ("virtualised_capped.live.txt", Live, cut(30_000, 44_938, AfterHook)),
        (
            "virtualised_capped.history.txt",
            History,
            just(Extent::HeadTail(HeadTail { of: 44_938, lines: 450, omitted: 41..=419, spill_cap: Some(10_000) })),
        ),
        ("virtualised_long_line.live.txt", Live, cut(30_000, 40_022, AfterHook)),
        // A cut through one long line: line 2 is touched, partly omitted.
        (
            "virtualised_long_line.history.txt",
            History,
            just(Extent::HeadTail(HeadTail { of: 40_022, lines: 3, omitted: 2..=2, spill_cap: None })),
        ),
    ]
}

#[test]
fn every_fixture_reads_as_its_lane_says() {
    let mut failures = Vec::new();
    for (name, lane, want) in expected() {
        let got = parse(&fixture(name), lane);
        if got != want {
            failures.push(format!("{name}: got {got:?}, want {want:?}"));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn every_fixture_in_the_manifest_is_read() {
    let manifest = std::fs::read_to_string(dir().join("MANIFEST")).unwrap();
    let read: Vec<&str> = expected().iter().map(|(n, ..)| *n).collect();
    let listed: Vec<&str> = manifest.lines().map(|l| l.split('\t').next().unwrap()).collect();
    for name in &listed {
        assert!(read.contains(name), "{name}: no expectation");
    }
    for name in &read {
        assert!(listed.contains(name), "{name}: not in MANIFEST");
    }
    assert_eq!(listed.len(), 39);
}

/// A fixture's framing, mutated: a digit, its place, a second one, a
/// fragment, a scan past its bound. None may read as a cut it isn't.
#[test]
fn mutated_framings_are_unknown() {
    let live = fixture("plain_cut.live.txt");
    let history = fixture("plain_cut.history.txt");
    let virt = fixture("virtualised.history.txt");
    let unknown = |text: &str, lane: Lane| parse(text, lane).extent == Extent::Unknown;
    // A number that disagrees with the bytes before it.
    assert!(unknown(&live.replace("showing first 30000]", "showing first 30001]"), Lane::Live));
    assert!(unknown(&live.replace("showing first 30000]", "showing first 030000]"), Lane::Live));
    assert!(unknown(&live.replace("50000 total", "30000 total"), Lane::Live), "of must exceed kept");
    // Not at the end: its last line opens a framing it doesn't finish.
    assert!(unknown(&format!("{live} "), Lane::Live));
    assert!(unknown(&format!("{history}\n"), Lane::History));
    // A fragment: cut through the marker.
    for cut in [3, 10, 30] {
        assert!(unknown(&live[..live.len() - cut], Lane::Live), "cut {cut}");
        assert!(unknown(&history[..history.len() - cut], Lane::History), "cut {cut}");
    }
    // History never reads a preview; Live never reads a virtualised note.
    let preview = fixture("preview_only.live.txt");
    assert!(unknown(&preview, Lane::History));
    assert_eq!(parse(&virt, Lane::Live).extent, Extent::Unknown);
    // The note's numbers must agree; its gap must be there.
    for (from, to) in [("offset=40 ", "offset=41 "), ("limit=379,", "limit=380,"), ("lines 41-419 are", "lines 419-41 are")] {
        assert!(virt.contains(from), "{from}");
        assert!(unknown(&virt.replace(from, to), Lane::History), "{from}");
    }
    let no_gap = virt.replace("[... lines 41-419 omitted ...]\n", "");
    assert!(unknown(&no_gap, Lane::History));
    // The gap must start a line.
    assert!(unknown(&virt.replace("\n[... lines 41-419", "x[... lines 41-419"), Lane::History));
    // A head left empty: the gap starts the text.
    let at = virt.find("[... lines").unwrap();
    assert!(matches!(parse(&virt[at..], Lane::History).extent, Extent::HeadTail(_)));
    // The whole can't be less than the head and tail kept: at least the
    // body less the gap's line and three LFs.
    let note = virt.rfind("[Output virtualised: ").unwrap();
    let least = note - "[... lines 41-419 omitted ...]\n".len() - 3;
    let with_of = |b: usize| virt.replace("44938 bytes, 450 lines", &format!("{b} bytes, 450 lines"));
    assert!(matches!(parse(&with_of(least), Lane::History).extent, Extent::HeadTail(HeadTail { of, .. }) if of == least));
    assert!(unknown(&with_of(least - 1), Lane::History));
    // The file cap is below the whole.
    let capped = fixture("virtualised_capped.history.txt");
    assert!(unknown(&capped.replace("first 10000 bytes.]", "first 44938 bytes.]"), Lane::History));
    assert!(matches!(parse(&capped.replace("first 10000 bytes.]", "first 44937 bytes.]"), Lane::History).extent, Extent::HeadTail(_)));
    assert!(unknown(&capped.replace("first 10000 bytes.]", "first 10000 bytes]"), Lane::History));
    // Past the scan bound: the gap out of reach is Unknown, never a scan.
    let at = virt.find("[... lines").unwrap();
    let far = format!("{}{}{}", &virt[..at + 31], "t".repeat(FRAMING_SCAN_MAX), &virt[at + 31..]);
    assert!(unknown(&far, Lane::History));
}

#[test]
fn framings_hand_made_for_each_branch() {
    // Short texts: no framing at all.
    assert_eq!(parse("", Lane::Live).extent, Extent::NoneRecognised);
    assert_eq!(parse("", Lane::History).extent, Extent::Unknown);
    assert_eq!(parse("ok", Lane::Journal).extent, Extent::NoneRecognised);
    // A journal cut: kept, and what it says it left out.
    let j = format!("{}\n… [7 more bytes not shown]", "x".repeat(10));
    assert_eq!(parse(&j, Lane::Journal), cut(10, 17, Scope::Journal));
    assert_eq!(parse(&j.replace("[7 ", "[0 "), Lane::Journal).extent, Extent::Unknown);
    assert_eq!(parse(&j.replace("[7 ", "[x "), Lane::Journal).extent, Extent::Unknown);
    assert_eq!(parse(&j, Lane::Live).extent, Extent::Unknown, "a journal's cut only on its lane");
    // Bash's own notice, uncut: stopped, no cut recognised.
    let b = format!("out\n{}262144{}", BASH_STOPPED.0, BASH_STOPPED.1);
    assert_eq!(parse(&b, Lane::Live), Framing { extent: Extent::NoneRecognised, stopped: Some(262_144) });
    assert_eq!(parse(&b.replace("262144", "x"), Lane::Live).stopped, None);
    // A legacy marker whose prefix count isn't the bytes before it.
    let t = format!("abc{}9{}3{}", TRUNCATED.0, TRUNCATED.1, TRUNCATED.2);
    assert_eq!(parse(&t, Lane::Live), cut(3, 9, Scope::AfterHook));
    assert_eq!(parse(&t, Lane::History), cut(3, 9, Scope::HistoryCutInput));
    assert_eq!(parse(&format!("x{t}"), Lane::Live).extent, Extent::Unknown);
    // A zero is a number: a cut that kept nothing.
    let zero = format!("{}5{}0{}", TRUNCATED.0, TRUNCATED.1, TRUNCATED.2);
    assert_eq!(parse(&zero, Lane::Live), cut(0, 5, Scope::AfterHook));
    // A multi-byte text whose scan window starts mid-char.
    let wide = format!("{}{t}", "é".repeat(FRAMING_SCAN_MAX));
    assert_eq!(parse(&wide, Lane::Live).extent, Extent::Unknown, "3 isn't the bytes before it");
}
