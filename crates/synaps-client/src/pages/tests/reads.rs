//! §7.2's cases W24 to W29: a page read is held to what was asked (rule
//! 12), an entry is a reason to read whatever `rev` it carries, and a held
//! page waits on the feed alone.

use super::Bench;
use super::model::{Bad, Model, Unread};
use crate::pages::reader::{Act, Listing};

/// `a` (and `b`) settled, `a` at r7, read and published.
fn at_r7() -> (Bench, String) {
    let mut b = Bench::settled(&["a", "b"]);
    for _ in 0..6 {
        b.m.edit("a");
    }
    b.run();
    let a = b.m.inc("a");
    b.r.want(&a);
    b.run();
    assert_eq!(b.r.published(&a).map(|p| p.rev), Some(7));
    (b, a)
}

fn text(b: &Bench, inc: &str) -> String {
    b.r.published(inc).unwrap().reply["page"]["blocks"][0]["body"]["text"].as_str().unwrap().to_string()
}

/// W24: `pages.get` answers an `ident` that isn't the `inc` asked for; a
/// page that isn't that identity's; kept values of another incarnation;
/// `unavailable`; `unavailable` for a change stored and not yet read back.
/// Nothing of the reply is published, and the page is held. It is asked
/// for again only when the feed names its `inc`, or on a new connection.
#[test]
fn w24_a_read_that_isnt_what_was_asked_publishes_nothing() {
    for bad in [Bad::Ident, Bad::Page, Bad::PageId, Bad::PageInc, Bad::Saved, Bad::Unavailable, Bad::Stored] {
        let mut b = Bench::settled(&["a", "b"]);
        let a = b.m.inc("a");
        b.m.bad.entry(a.clone()).or_default().push_back(bad.clone());
        b.r.want(&a);
        b.run();
        assert_eq!(b.r.published(&a), None, "{bad:?}");
        assert!(b.r.held(&a), "{bad:?}");
        assert_eq!(b.sent("pages.get"), 1, "{bad:?}");
        b.time_out();
        b.m.edit("b");
        b.run();
        assert_eq!(b.sent("pages.get"), 1, "{bad:?}: asked again with no entry naming it");
        b.m.edit("a");
        b.run();
        assert_eq!(b.sent("pages.get"), 2, "{bad:?}");
        assert_eq!(b.r.published(&a).map(|p| p.rev), Some(2), "{bad:?}");
        assert!(!b.r.held(&a));
    }
    let mut b = Bench::settled(&["a"]);
    let a = b.m.inc("a");
    b.m.bad.entry(a.clone()).or_default().push_back(Bad::Ident);
    b.r.want(&a);
    b.run();
    assert!(b.r.held(&a));
    b.drop_conn();
    b.advance(1_000);
    assert_eq!(b.sent("pages.get"), 2, "a new connection didn't ask again");
    assert_eq!(b.r.published(&a).map(|p| p.rev), Some(1));
}

/// W25: the client holds a page at r7; an entry `{id, inc, rev: 7}` comes,
/// and the index walked again gives its row equal to the held one, field
/// for field. The page's content differs (a block's text, and a kept
/// value): it is read again, once, and published though its `rev` is the
/// one held.
#[test]
fn w25_an_entry_at_the_rev_held_is_read_and_published() {
    let (mut b, a) = at_r7();
    let row = b.row("a");
    let (gets, walks) = (b.sent("pages.get"), b.r.counts().index_walks);
    b.m.touch("a", "written behind the owner", Some("kept again"));
    b.run();
    assert_eq!(b.r.counts().index_walks, walks + 1);
    assert_eq!(b.row("a"), row, "the row isn't equal field for field");
    assert_eq!(b.sent("pages.get"), gets + 1, "an entry at the rev held wasn't read once");
    let p = b.r.published(&a).unwrap();
    assert_eq!(p.rev, 7);
    assert_eq!(text(&b, &a), "written behind the owner");
    assert_eq!(p.reply["saved"]["forms"]["f"]["values"]["v"], "kept again");
}

/// W26: the client has published a page at r7. The feed names it, and the
/// index walked again gives its row `damaged`, with the same `inc`: the row
/// is given as `damaged`, and no act but a damaged page's is offered. Apart
/// from that, a `pages.get` reply for that `inc` at r4 under the same
/// `boot` publishes nothing, and isn't asked for again in a loop. Live
/// again at r7, the page is read and published; on a new `boot`, live at
/// r4, r4 is taken.
#[test]
fn w26_a_damaged_row_and_a_lower_rev() {
    let (mut b, a) = at_r7();
    b.m.set_state("a", "damaged");
    b.run();
    assert_eq!((b.row("a")["state"].as_str(), b.row("a")["inc"].as_str()), (Some("damaged"), Some(a.as_str())));
    assert_eq!(b.r.offers(&a), [Act::Trash], "a damaged page offers its delete and nothing else");
    assert_eq!(b.r.published(&a).map(|p| p.rev), Some(7), "last good was let go");
    b.m.set_state("a", "live");
    b.run();
    assert_eq!(b.r.published(&a).map(|p| p.rev), Some(7));
    assert!(!b.r.held(&a));

    let (mut b, a) = at_r7();
    b.m.bad.entry(a.clone()).or_default().push_back(Bad::Rev(4));
    b.m.name("a");
    b.run();
    let gets = b.sent("pages.get");
    assert_eq!(b.r.published(&a).map(|p| p.rev), Some(7), "a lower rev took r7's place");
    b.time_out();
    b.time_out();
    assert_eq!(b.sent("pages.get"), gets, "the lower rev was asked for again");
    b.drop_conn();
    b.m.restart("b-2");
    b.m.page("a").rev = 4;
    b.advance(1_000);
    let p = b.r.published(&a).unwrap();
    assert_eq!((p.rev, p.boot.as_str()), (4, "b-2"), "a new boot's r4 wasn't taken");
}

/// W27: the client reads a page whose row is live at r7, and the model
/// answers `unavailable`: its files aren't the page last checked. The test
/// puts them back, and the model's check passes. One entry comes on the
/// same connection; the index walked again gives the row equal to the held
/// one; the page is read once and published, and no longer held. Before
/// the entry the client sent nothing for the page and made no connection.
#[test]
fn w27_the_end_of_a_refusal_is_one_entry_on_the_same_connection() {
    let mut b = Bench::settled(&["a", "b"]);
    for _ in 0..6 {
        b.m.edit("a");
    }
    b.run();
    let a = b.m.inc("a");
    let row = b.row("a");
    b.m.page("a").unread = Some(Unread::Mismatch);
    b.r.want(&a);
    b.run();
    assert!(b.r.held(&a) && b.r.published(&a).is_none());
    let (conn, connects, gets, walks) = (b.conn(), b.m.connects, b.sent("pages.get"), b.r.counts().index_walks);
    b.time_out();
    b.time_out();
    assert_eq!((b.sent("pages.get"), b.r.counts().index_walks), (gets, walks), "sent for the page before its entry");
    b.m.page("a").unread = None;
    b.m.check(true);
    b.run();
    assert_eq!((b.conn(), b.m.connects), (conn, connects));
    assert_eq!(b.r.counts().index_walks, walks + 1);
    assert_eq!(b.row("a"), row);
    assert_eq!(b.sent("pages.get"), gets + 1);
    assert_eq!(b.r.published(&a).map(|p| p.rev), Some(7));
    assert!(!b.r.held(&a));
    assert_eq!(b.r.index_state(), Listing::Settled);
}

/// W28: `unavailable`: a record couldn't be read, every byte as it was. Its
/// check fails three times running, then passes. While it fails no entry
/// comes, and the client sends no `pages.get`, no walk and no connection
/// for the page: its parked `wait` times out and is sent again, and that is
/// all. After the check that passes: one entry, one walk, one read, and the
/// page is published.
#[test]
fn w28_a_check_that_fails_is_no_entry() {
    let mut b = Bench::settled(&["a"]);
    let a = b.m.inc("a");
    b.m.page("a").unread = Some(Unread::Io);
    b.r.want(&a);
    b.run();
    assert!(b.r.held(&a));
    let before = b.r.counts().clone();
    let connects = b.m.connects;
    for _ in 0..3 {
        b.m.check(false);
        b.time_out();
    }
    let now = b.r.counts();
    assert_eq!(now.of("pages.wait"), before.of("pages.wait") + 3, "{now:?}");
    assert_eq!(now.requests(), before.requests() + 3, "more than the parked wait was sent: {now:?}");
    assert_eq!(b.m.connects, connects);
    b.m.page("a").unread = None;
    b.m.check(true);
    b.run();
    let now = b.r.counts();
    assert_eq!((now.index_walks, now.of("pages.get")), (before.index_walks + 1, before.of("pages.get") + 1));
    assert_eq!(b.r.published(&a).map(|p| p.rev), Some(1));
}

/// W29: an entry names a page the client has published at r7, and the read
/// that follows is `unavailable`. A check passes, and the read after its
/// entry is `unavailable` again: the fault is back. Then a check passes
/// with the fault gone. What was published stays as last good while the
/// page is held; each entry is one read and no more, nothing is sent
/// between them; the last read is published, at r7, with the content it
/// had.
#[test]
fn w29_a_fault_that_comes_back_is_held_each_time() {
    let (mut b, a) = at_r7();
    let had = text(&b, &a);
    let gets = b.sent("pages.get");
    b.m.page("a").unread = Some(Unread::Io);
    b.m.name("a");
    b.run();
    assert!(b.r.held(&a));
    assert_eq!(b.r.published(&a).map(|p| p.rev), Some(7), "last good was let go");
    assert_eq!(b.sent("pages.get"), gets + 1);
    b.time_out();
    assert_eq!(b.sent("pages.get"), gets + 1, "asked between two entries");
    b.m.check(true);
    b.run();
    assert!(b.r.held(&a));
    assert_eq!(b.sent("pages.get"), gets + 2);
    b.time_out();
    b.m.page("a").unread = None;
    b.m.check(true);
    b.run();
    assert_eq!(b.sent("pages.get"), gets + 3);
    assert!(!b.r.held(&a));
    assert_eq!(b.r.published(&a).map(|p| p.rev), Some(7));
    assert_eq!(text(&b, &a), had);
}

/// A page shown is read once, and again only as the feed names it: asked
/// for again while published or held, it isn't read; let go, it isn't
/// read again as the feed names it.
#[test]
fn a_page_is_read_as_the_feed_names_it_and_only_while_wanted() {
    let mut b = Bench::settled(&["a", "b"]);
    let (a, bb) = (b.m.inc("a"), b.m.inc("b"));
    b.r.want(&a);
    b.run();
    assert_eq!((b.sent("pages.get"), b.r.published(&a).map(|p| p.rev)), (1, Some(1)));
    b.r.want(&a);
    b.run();
    assert_eq!(b.sent("pages.get"), 1, "a published page read again with no entry");
    b.m.bad.entry(bb.clone()).or_default().push_back(Bad::Ident);
    b.r.want(&bb);
    b.run();
    assert!(b.r.held(&bb));
    b.r.want(&bb);
    b.run();
    assert_eq!(b.sent("pages.get"), 2, "a held page read again with no entry");
    b.r.unwant(&a);
    assert_eq!(b.r.published(&a), None);
    b.m.edit("a");
    b.run();
    assert_eq!(b.sent("pages.get"), 2, "a page let go was read as the feed named it");
}

/// The read requests of `inc` taken by the model, on any connection.
fn gets_of(b: &Bench, inc: &str) -> usize {
    b.m.log.iter().filter(|(_, m, p)| m == "pages.get" && p["inc"] == inc).count()
}

/// Shady, round 2, P2-1: after a `reset` the desk "reads what it shows
/// again" (§7.2). `a` is published at r7; its content changes at that rev
/// (behind the owner), and 256 changes more push that entry out of the
/// feed, so the parked wait answers `reset` on the same connection. The
/// lists are walked again, and `a` is read once more and published with
/// its new content, though no entry named it. Once: the timeouts after it
/// read nothing.
#[test]
fn a_reset_reads_the_pages_shown_again() {
    let (mut b, a) = at_r7();
    let (conn, starts, gets) = (b.conn(), b.r.counts().starts, b.sent("pages.get"));
    b.m.touch("a", "changed behind the owner", None);
    for _ in 0..256 {
        b.m.edit("b");
    }
    assert!(!b.r.last_good(&a));
    assert!(b.step());
    assert!(b.r.last_good(&a), "what is shown isn't last good after a reset");
    assert_eq!(text(&b, &a), "a r7", "last good was let go");
    b.run();
    assert!(!b.r.last_good(&a), "still last good after its read");
    assert_eq!((b.conn(), b.r.counts().starts), (conn, starts + 1), "not a reset on the same connection");
    assert_eq!((b.r.index_state(), b.r.position()), (Listing::Settled, Some(("b-1", b.m.seq))));
    assert_eq!(b.sent("pages.get"), gets + 1, "a reset didn't read the page shown again");
    assert_eq!(text(&b, &a), "changed behind the owner");
    assert_eq!(b.r.published(&a).map(|p| p.rev), Some(7));
    b.time_out();
    b.time_out();
    assert_eq!(b.sent("pages.get"), gets + 1, "read again with no entry and no start");
}

/// Shady, round 2, P2-1: a page held after `unavailable` is read again by
/// a reset. Refused again, it is held and waits on the feed alone: no
/// timer, no loop. Then its recovery entry is lost to a reset too: that
/// reset reads it, and it is published, no longer held.
#[test]
fn a_reset_reads_a_held_page_again_and_never_loops() {
    let (mut b, a) = at_r7();
    let had = text(&b, &a);
    b.m.page("a").unread = Some(Unread::Mismatch);
    b.m.name("a");
    b.run();
    assert!(b.r.held(&a));
    let (conn, connects, gets) = (b.conn(), b.m.connects, b.sent("pages.get"));
    for _ in 0..257 {
        b.m.edit("b");
    }
    b.run();
    assert_eq!(b.sent("pages.get"), gets + 1, "a reset didn't read the held page again");
    assert!(b.r.held(&a), "refused again, and not held");
    assert_eq!(b.r.published(&a).map(|p| p.rev), Some(7), "last good was let go");
    for _ in 0..3 {
        b.time_out();
    }
    b.advance(60_000);
    assert_eq!((b.sent("pages.get"), b.conn(), b.m.connects), (gets + 1, conn, connects), "a held page was asked for with no entry");
    // The check passes: its entry for `a`, pushed out by 256 changes more.
    b.m.page("a").unread = None;
    b.m.check(true);
    for _ in 0..256 {
        b.m.edit("b");
    }
    b.run();
    assert_eq!(b.conn(), conn);
    assert_eq!(b.r.index_state(), Listing::Settled);
    assert_eq!(b.sent("pages.get"), gets + 2, "a reset that lost the recovery entry didn't read the page");
    assert!(!b.r.held(&a));
    assert_eq!(text(&b, &a), had);
}

/// Shady, round 2, P2-1: a walk's lower `seq` is rule 7's start as a
/// `reset` is, and reads what is shown again too. `b`'s entry makes the
/// index walked; while the walk is under way `a` changes at its rev, and
/// the walk's reply says a lower `seq`. The walk made again takes its
/// position after `a`'s entry, which is never heard: only the start's read
/// gives `a`'s new content.
#[test]
fn a_lower_seq_reads_the_pages_shown_again() {
    use serde_json::json;
    let (mut b, a) = at_r7();
    let (starts, gets) = (b.r.counts().starts, b.sent("pages.get"));
    b.m.edit("b");
    assert!(b.step(), "the parked wait didn't answer");
    assert_eq!(b.r.index_state(), Listing::Stale);
    b.m.touch("a", "changed during a walk", None);
    let pos = b.r.position().unwrap().1;
    b.m.tamper_index.push_back(Box::new(move |v| v["seq"] = json!(pos - 1)));
    b.run();
    assert_eq!(b.r.counts().starts, starts + 1, "the lower seq wasn't a start");
    assert_eq!(b.r.index_state(), Listing::Settled);
    assert_eq!(b.sent("pages.get"), gets + 1, "a lower seq didn't read the page shown again");
    assert_eq!(text(&b, &a), "changed during a walk");
}

/// Shady, round 2, P2-1: a read in flight when a `reset` comes is never
/// sent twice at once, and doesn't stand for the reset's read: one more is
/// sent once it answers. `bb`'s first read rides behind the parked wait,
/// and that wait answers `reset`.
#[test]
fn a_read_in_flight_at_a_reset_is_read_once_more_after_it() {
    let (mut b, a) = at_r7();
    let bb = b.m.inc("b");
    for _ in 0..257 {
        b.m.edit("b");
    }
    b.r.want(&bb);
    b.flush();
    assert_eq!(gets_of(&b, &bb), 1);
    let starts = b.r.counts().starts;
    assert!(b.step());
    assert_eq!(b.r.counts().starts, starts + 1, "the wait didn't answer reset");
    assert_eq!(gets_of(&b, &bb), 1, "a read sent again while one was in flight");
    b.run();
    assert_eq!(gets_of(&b, &bb), 2, "the read in flight stood for the reset's");
    assert_eq!(gets_of(&b, &a), 2, "the published page wasn't read again");
    assert_eq!(b.r.published(&bb).map(|p| p.rev), Some(258));
    b.time_out();
    assert_eq!((gets_of(&b, &a), gets_of(&b, &bb)), (2, 2));
}

/// Steps the connection until the next reply it gives is a `pages.index`
/// with no position held (the baseline a start's walk takes), then
/// `then`: the latest moment before that baseline, whatever order the
/// reader sent its requests in.
fn just_before_the_baseline(b: &mut Bench, then: impl FnOnce(&mut Bench)) {
    b.flush();
    for _ in 0..64 {
        let c = b.conn();
        let next = b.m.conns.get(&c).and_then(|q| q.front()).map(|(_, m, _)| m.clone());
        if next.as_deref() == Some("pages.index") && b.r.position().is_none() {
            return then(b);
        }
        assert!(b.step(), "no index walked after the start (next: {next:?})");
    }
    panic!("no baseline");
}

/// Shady, round 2, P2-R2-1 (his recipe, the order left to the reader): a
/// start's read of what is shown stands only from the start's new
/// position. `a` is published at r7; 257 changes make the parked wait
/// answer `reset`; then `a` changes at its rev at the last moment before
/// the walk's first reply takes the position. That change is behind the
/// position, never heard: a read before the baseline would leave `a` stale
/// for good and say it current. Read once, after it: the new content.
#[test]
fn a_change_between_a_resets_read_and_its_baseline_is_read() {
    let (mut b, a) = at_r7();
    let gets = gets_of(&b, &a);
    for _ in 0..257 {
        b.m.edit("b");
    }
    let starts = b.r.counts().starts;
    assert!(b.step(), "the parked wait didn't answer");
    assert_eq!(b.r.counts().starts, starts + 1, "not a reset");
    just_before_the_baseline(&mut b, |b| b.m.touch("a", "changed between the reset and its baseline", None));
    assert!(b.r.last_good(&a));
    b.run();
    assert_eq!(b.r.index_state(), Listing::Settled);
    assert_eq!(text(&b, &a), "changed between the reset and its baseline", "a read before the baseline stood for the start's");
    assert!(!b.r.last_good(&a));
    assert_eq!(gets_of(&b, &a), gets + 1, "read once, from the new position");
    b.time_out();
    b.time_out();
    assert_eq!(gets_of(&b, &a), gets + 1, "read again with no entry and no start");
}

/// Shady, round 2, P2-R2-1, held: `a` is held (`unavailable`, its check
/// owed). A reset; then, before the walk's first reply, the check passes,
/// its entry for `a` behind the position to come. Read from the new
/// position, `a` is published, no longer held: a refusal read before the
/// baseline would hold it for good.
#[test]
fn a_held_page_recovered_before_the_baseline_is_read() {
    let (mut b, a) = at_r7();
    let had = text(&b, &a);
    b.m.page("a").unread = Some(Unread::Mismatch);
    b.m.name("a");
    b.run();
    assert!(b.r.held(&a));
    let gets = gets_of(&b, &a);
    for _ in 0..257 {
        b.m.edit("b");
    }
    assert!(b.step(), "the parked wait didn't answer");
    just_before_the_baseline(&mut b, |b| {
        b.m.page("a").unread = None;
        b.m.check(true);
    });
    b.run();
    assert_eq!(b.r.index_state(), Listing::Settled);
    assert!(!b.r.held(&a), "recovered before the baseline, and held");
    assert_eq!(text(&b, &a), had);
    assert_eq!(gets_of(&b, &a), gets + 1);
}

/// Shady, round 2, P2-R2-1, a lower `seq`: a walk's reply says a `seq`
/// below the position (rule 7's start), and `a` changes at its rev before
/// the walk made again takes its position. Read from that position: the
/// new content.
#[test]
fn a_change_before_a_lower_seqs_baseline_is_read() {
    use serde_json::json;
    let (mut b, a) = at_r7();
    let (starts, gets) = (b.r.counts().starts, gets_of(&b, &a));
    b.m.edit("b");
    assert!(b.step(), "the parked wait didn't answer");
    assert_eq!(b.r.index_state(), Listing::Stale);
    let pos = b.r.position().unwrap().1;
    b.m.tamper_index.push_back(Box::new(move |v| v["seq"] = json!(pos - 1)));
    just_before_the_baseline(&mut b, |b| b.m.touch("a", "changed before the walk made again", None));
    assert_eq!(b.r.counts().starts, starts + 1, "the lower seq wasn't a start");
    b.run();
    assert_eq!(b.r.index_state(), Listing::Settled);
    assert_eq!(text(&b, &a), "changed before the walk made again", "a read before the baseline stood for the start's");
    assert_eq!(gets_of(&b, &a), gets + 1);
}

/// Shady, round 2, P2-R2-1, a first connection: `a` is wanted before
/// there is one, and changes at its rev before the first walk's first
/// reply. Read from the position that reply takes: the new content.
#[test]
fn a_first_connection_reads_from_its_baseline() {
    let mut m = Model::new();
    m.make("a");
    let mut b = Bench::new(m);
    let a = b.m.inc("a");
    b.r.want(&a);
    just_before_the_baseline(&mut b, |b| b.m.touch("a", "changed before the first baseline", None));
    b.run();
    assert_eq!(b.r.index_state(), Listing::Settled);
    assert_eq!(text(&b, &a), "changed before the first baseline", "read before the baseline");
    assert_eq!(gets_of(&b, &a), 1);
}

/// Shady, round 2, P2-R2-1, a new connection (rule 7's third start): `a`
/// is published at r7, the connection drops, and on the next one `a`
/// changes at its rev before the first walk's first reply. Read from that
/// position: the new content.
#[test]
fn a_new_connection_reads_what_is_shown_from_its_baseline() {
    let (mut b, a) = at_r7();
    let (conn, gets) = (b.conn(), gets_of(&b, &a));
    b.drop_conn();
    b.now += 1_000;
    b.r.tick(b.now);
    just_before_the_baseline(&mut b, |b| b.m.touch("a", "changed before the new connection's baseline", None));
    assert_ne!(b.conn(), conn);
    b.run();
    assert_eq!(b.r.index_state(), Listing::Settled);
    assert_eq!(text(&b, &a), "changed before the new connection's baseline", "read before the baseline");
    assert_eq!(gets_of(&b, &a), gets + 1);
}

/// W5 with pages shown (Shady, round 2): a `reset` after every walk, two
/// pages wanted. Each start reads each page once, and only after its walk
/// took the position: the requests are one pattern, nine times over (the
/// walks at 0, 1, 3, 7, 15, 31, 61, 91 and 121 s, as W5's), and the last
/// start's reads wait for its walk.
#[test]
fn resets_in_a_row_read_each_page_shown_once_a_start_from_its_baseline() {
    let mut m = Model::new();
    m.make("a");
    m.make("b");
    m.resets = true;
    let mut b = Bench::new(m);
    let (a, bb) = (b.m.inc("a"), b.m.inc("b"));
    b.r.want(&a);
    b.r.want(&bb);
    b.run_for(121_000);
    assert_eq!(b.sent("pages.index"), 9, "{:?}", b.r.counts());
    assert_eq!((gets_of(&b, &a), gets_of(&b, &bb)), (9, 9), "{:?}", b.r.counts());
    assert_eq!(b.m.sent(b.conn()), ["pages.index", "pages.get", "pages.get", "pages.wait"].repeat(9));
    assert_eq!(b.r.counts().requests(), 36, "{:?}", b.r.counts());
    assert!(b.r.last_good(&a) && b.r.last_good(&bb), "a start's read owed, and what is shown current");
}

/// Shady, round 2, P3-R2-2: with no connection, what is published draws
/// as last good: when the connection ends, through the lane's back-off
/// and a refused retry, and on the new connection until its read answers.
/// Then current again.
#[test]
fn what_is_shown_is_last_good_while_the_lane_is_down() {
    let (mut b, a) = at_r7();
    let connects = b.m.connects;
    assert!(!b.r.last_good(&a), "last good before the connection ended");
    b.drop_conn();
    assert!(b.r.conn().is_none());
    assert!(b.r.last_good(&a), "no connection, and what is shown is said current");
    assert_eq!(text(&b, &a), "a r7", "last good was let go");
    b.advance(999);
    assert!(b.r.conn().is_none());
    assert!(b.r.last_good(&a), "in the lane's back-off");
    b.m.refuse_connect = Some("the lane refused".into());
    b.advance(1);
    assert_eq!((b.m.connects, b.r.conn().is_none()), (connects + 1, true), "not tried again, and refused");
    assert!(b.r.last_good(&a), "a retry refused");
    b.m.refuse_connect = None;
    b.now += 2_000;
    b.r.tick(b.now);
    b.flush();
    assert!(b.r.conn().is_some(), "not connected again");
    assert!(b.r.last_good(&a), "connected again, its read not answered");
    b.run();
    assert_eq!(b.r.index_state(), Listing::Settled);
    assert!(!b.r.last_good(&a), "read on the new connection, and still last good");
    assert_eq!(text(&b, &a), "a r7");
}
