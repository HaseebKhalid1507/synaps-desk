//! Shady #124 R2-P2-1: one owner for the kit's reduced-motion flag. On
//! Linux two readers follow the OS's portal: gpui-base's own, which
//! `gpui_kit::init` starts, and the app's (`motion_portal.rs`). Base
//! writes the flag on each reading while the flag holds what Base last
//! wrote (gpui-base 0.9.1 `reduce_motion.rs:89–101`), so a pin equal to
//! that is no pin to it; and which reader hears a change first is the
//! bus's to say. Here the app's follower runs on a portal the test
//! answers ([`Fake`]) and Base's on its rule ([`base_hears`]: the tests'
//! scheduler starts neither real one), in both orders. A pinned level
//! holds: the level, and the kit's flag wherever it is read (a frame, an
//! input before the frame).
//!
//! Each case's doc says what turns it red on `63f4f4f`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::pin::Pin;
use std::rc::Rc;

use futures_lite::Stream;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Global, KeyDownEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    PlatformInput, ScrollDelta, ScrollEvent, TestAppContext, point, px,
};

use super::settings_continuity_tests::{NARROW, Page, click, drawn, find, page, saved};
use super::settle;
use crate::motion::{Level, Os};
use crate::motion_portal::{Changed, KEY, NAMESPACE, Portal};

// ── the portal the test answers ───────────────────────────────────────

/// A value as the portal sends one.
#[derive(Clone, Copy, Debug)]
enum V {
    /// `ReadOne`'s and a signal's: `1` reduced, `0` no preference.
    U32(u32),
    /// The older `Read`'s: a variant in a variant.
    Nested(u32),
    /// Not a reading.
    Str(&'static str),
}

impl V {
    fn owned(self) -> zbus::OwnedVariant {
        let v = match self {
            V::U32(n) => zbus::Variant::from(n),
            V::Nested(n) => zbus::Variant::Variant(Box::new(zbus::Variant::from(n))),
            V::Str(s) => zbus::Variant::from(s),
        };
        zbus::OwnedVariant::try_from(v).expect("an owned value")
    }
}

type Replies = (async_channel::Sender<Option<zbus::OwnedVariant>>, async_channel::Receiver<Option<zbus::OwnedVariant>>);

/// A portal the test answers. Each method's replies come in turn as the
/// test gives them (none: an error), and a method asked before its reply
/// waits for it; a signal goes to whoever listens then (one sent before a
/// subscription is lost, as on the bus). Absent: no subscription (no
/// session bus, no Settings interface).
#[derive(Clone, Default)]
struct Fake(Rc<Inner>);

#[derive(Default)]
struct Inner {
    absent: bool,
    replies: RefCell<HashMap<&'static str, Replies>>,
    listeners: RefCell<Vec<async_channel::Sender<Changed>>>,
    asked: RefCell<Vec<&'static str>>,
}

impl Fake {
    fn absent() -> Fake {
        Fake(Rc::new(Inner { absent: true, ..Default::default() }))
    }

    fn replies(&self, method: &'static str) -> Replies {
        self.0.replies.borrow_mut().entry(method).or_insert_with(async_channel::unbounded).clone()
    }

    /// `method`'s next reply: `v`, or an error.
    fn reply(&self, method: &'static str, v: Option<V>) {
        self.replies(method).0.try_send(v.map(V::owned)).expect("a reply queued");
    }

    /// A `SettingChanged` with this body (none: a body of another shape).
    fn signal(&self, body: Option<(&str, &str, V)>) {
        let body: Changed = body.map(|(ns, key, v)| (ns.to_string(), key.to_string(), v.owned()));
        self.0.listeners.borrow_mut().retain(|l| l.try_send(body.clone()).is_ok());
    }

    fn asked(&self) -> Vec<&'static str> {
        self.0.asked.borrow().clone()
    }
}

impl Portal for Fake {
    async fn listen(&self) -> Option<Pin<Box<dyn Stream<Item = Changed>>>> {
        if self.0.absent {
            return None;
        }
        let (tx, rx) = async_channel::unbounded();
        self.0.listeners.borrow_mut().push(tx);
        Some(Box::pin(rx))
    }

    async fn ask(&self, method: &'static str) -> Option<zbus::OwnedVariant> {
        self.0.asked.borrow_mut().push(method);
        let replies = self.replies(method).1;
        replies.recv().await.ok().flatten()
    }
}

/// The app's follower started on `portal`, as the launch starts it on the
/// session bus's ([`crate::motion_portal::follow`]).
fn follow(cx: &mut TestAppContext, portal: &Fake) {
    let portal = portal.clone();
    cx.update(|cx| cx.spawn(async move |cx| crate::motion_portal::run(&portal, cx).await).detach());
    cx.run_until_parked();
}

// ── gpui-base's follower ──────────────────────────────────────────────

/// What gpui-base 0.9.1's follower last wrote into the kit's flag
/// (`reduce_motion.rs:40–43`).
#[derive(Default)]
struct Base {
    applied: Option<bool>,
}

impl Global for Base {}

/// A reading reaching gpui-base's follower, applied as it applies one
/// (`reduce_motion.rs:89–101`): written while the flag holds what Base
/// last wrote (at first, GPUI's `false`), else left.
fn base_hears(reduce: bool, cx: &mut App) {
    let applied = cx.try_global::<Base>().and_then(|b| b.applied);
    if cx.reduce_motion() != applied.unwrap_or(false) {
        return;
    }
    cx.set_reduce_motion(reduce);
    cx.default_global::<Base>().applied = Some(reduce);
}

/// Which reader hears the OS first.
#[derive(Clone, Copy, Debug)]
enum First {
    App,
    Base,
}

/// The OS's word `reduce` reaching both readers, `first` first, the
/// window drawn after each: the app's through `app` (the portal's reply
/// or signal), Base's through its rule.
fn turns(cx: &mut TestAppContext, w: AnyWindowHandle, first: First, reduce: bool, app: impl Fn()) {
    let order = match first {
        First::App => [First::App, First::Base],
        First::Base => [First::Base, First::App],
    };
    for who in order {
        match who {
            First::App => app(),
            First::Base => cx.update(|cx| base_hears(reduce, cx)),
        }
        settle(cx, w, 8);
    }
}

/// Both readers' first reading of the OS: `reduce` (the app's `ReadOne`).
fn first_reading(cx: &mut TestAppContext, w: AnyWindowHandle, portal: &Fake, reduce: bool, first: First) {
    turns(cx, w, first, reduce, || portal.reply("ReadOne", Some(V::U32(u32::from(reduce)))));
}

/// The OS changing to `reduce`, signalled to both.
fn os_changes(cx: &mut TestAppContext, w: AnyWindowHandle, portal: &Fake, reduce: bool, first: First) {
    turns(cx, w, first, reduce, || portal.signal(Some((NAMESPACE, KEY, V::U32(u32::from(reduce))))));
}

// ── the app ───────────────────────────────────────────────────────────

/// Nothing read and nothing pinned, as a launch with no choice saved:
/// GPUI's flag (`false`), nothing Base wrote yet.
fn fresh(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Base::default());
        cx.set_global(Os::default());
        cx.set_reduce_motion(false);
        Level::follow_os(cx);
    });
}

/// Settings' page `name`, as a launch with nothing pinned, the app's
/// follower on a portal not yet answering.
fn launch(cx: &mut TestAppContext, name: &str) -> (Page, Fake) {
    let pg = page(cx, name, NARROW);
    fresh(cx);
    let portal = Fake::default();
    follow(cx, &portal);
    (pg, portal)
}

fn level_now(cx: &mut TestAppContext) -> Level {
    cx.update(|cx| Level::current(cx))
}

fn kit_reduces(cx: &mut TestAppContext) -> bool {
    cx.update(|cx| cx.reduce_motion())
}

/// The OS's word as the app last read it.
fn heard(cx: &mut TestAppContext) -> Option<bool> {
    cx.update(|cx| cx.try_global::<Os>().and_then(|o| o.heard))
}

fn os_level(reduce: bool) -> Level {
    if reduce { Level::Reduced } else { Level::Full }
}

/// Motion pinned to `level` in Settings, saved.
fn pin(cx: &mut TestAppContext, pg: &Page, level: Level) {
    find(cx, pg.w, "motion");
    click(cx, pg.w, &format!("choice motion {}", level.key()));
    saved(cx, pg);
}

/// Motion's ↺, enabled, clicked, saved.
fn reset(cx: &mut TestAppContext, pg: &Page) {
    assert!(drawn(cx, pg.w, "reset motion"), "its ↺, enabled");
    click(cx, pg.w, "reset motion");
    saved(cx, pg);
}

// ── who holds the flag ────────────────────────────────────────────────

/// Shady's counterexample: both readers have read the OS saying the
/// pin's level (Base first: Base last wrote the pin's flag); pinned; the
/// OS changes while pinned, back and forth, each change heard by both,
/// `first` first. For each level and each order: the OS's word kept, the
/// level and the kit's flag the pin's. Reset: the OS's word as last read,
/// with no new reading; then followed, whichever reader hears first.
/// Red on `63f4f4f`: the app's reader first, Base's write takes the flag
/// from the pin.
#[gpui_kit::test]
fn a_pin_holds_the_kits_flag_whichever_reader_hears_first(cx: &mut TestAppContext) {
    for level in Level::ALL {
        for first in [First::App, First::Base] {
            let case = format!("{} pinned, {first:?} first", level.key());
            let (pg, portal) = launch(cx, &format!("motion-owner-{}-{first:?}", level.key()));
            let w = pg.w;
            let p = level != Level::Full;
            // Base's first: it writes the reading (the app's, first, would
            // leave Base's own last write behind the flag).
            first_reading(cx, w, &portal, p, First::Base);
            assert_eq!((level_now(cx), kit_reduces(cx)), (os_level(p), p), "{case}: following the OS");
            pin(cx, &pg, level);
            for r in [!p, p, !p] {
                os_changes(cx, w, &portal, r, first);
                assert_eq!(heard(cx), Some(r), "{case}: the OS's word kept");
                assert_eq!(level_now(cx), level, "{case}: the pin holds, the OS saying reduced: {r}");
                assert_eq!(kit_reduces(cx), p, "{case}: the kit's flag the pin's, the OS saying reduced: {r}");
            }
            reset(cx, &pg);
            assert_eq!((level_now(cx), kit_reduces(cx)), (os_level(!p), !p), "{case}: reset: the OS's word now, with no new reading");
            for r in [p, !p] {
                os_changes(cx, w, &portal, r, first);
                assert_eq!((level_now(cx), kit_reduces(cx)), (os_level(r), r), "{case}: followed, the OS saying reduced: {r}");
            }
        }
    }
}

/// A level pinned before the OS's first reading (the portal answers a
/// moment after the launch). Full, the OS saying reduced: Base's first
/// reading meets GPUI's `false`, the pin's flag, and writes over it; the
/// pin holds the flag, in both orders; reset, the level is the reading's.
/// Reduced, the OS saying full: Base leaves the flag (a control). Red on
/// `63f4f4f`: Full, the app's reader first.
#[gpui_kit::test]
fn a_level_pinned_before_the_first_reading_holds_the_kits_flag(cx: &mut TestAppContext) {
    for (level, os) in [(Level::Full, true), (Level::Reduced, false)] {
        for first in [First::App, First::Base] {
            let case = format!("{} pinned, the OS saying reduced: {os}, {first:?} first", level.key());
            let pg = page(cx, &format!("motion-owner-early-{}-{first:?}", level.key()), NARROW);
            let w = pg.w;
            fresh(cx);
            pin(cx, &pg, level);
            let portal = Fake::default();
            follow(cx, &portal);
            first_reading(cx, w, &portal, os, first);
            assert_eq!(heard(cx), Some(os), "{case}: the OS's word kept");
            assert_eq!((level_now(cx), kit_reduces(cx)), (level, level != Level::Full), "{case}: the pin holds the flag");
            reset(cx, &pg);
            assert_eq!((level_now(cx), kit_reduces(cx)), (os_level(os), os), "{case}: reset: the first reading's level");
        }
    }
}

/// Before the frame: Base's write has landed (its update done, the window
/// to be drawn: its refresh) and an input comes first, as the platform
/// may send one before it asks for the frame. Reduced pinned, Base last
/// wrote its flag; each input on its own such write. The input finds the
/// pin's flag, and so does what it reaches: a mouse move, a press, a
/// scroll (the kit's scroll bounce reads the flag in its handler), and a
/// key (GPUI draws a window that needs it before a key, gpui-pre 0.3.12
/// `window.rs:6293–6296`). A mouse event's element handler (the tests'
/// probe, painted after the hold's listener, as the app's elements are)
/// meets the pin's flag too: the hold is the capture phase's, ahead of
/// every element's. Red on `63f4f4f`: Base's flag in each; the element's
/// handler, with the hold in the bubble phase (mutant T4).
#[gpui_kit::test]
fn an_input_before_the_frame_finds_the_pins_flag(cx: &mut TestAppContext) {
    let (pg, portal) = launch(cx, "motion-owner-input");
    let w = pg.w;
    first_reading(cx, w, &portal, true, First::Base);
    pin(cx, &pg, Level::Reduced);
    // The window's last corner: no row or control under it.
    let at = point(px(NARROW.0 - 2.), px(NARROW.1 - 2.));
    let key = Keystroke::parse("f19").expect("a key");
    let inputs = [
        ("a mouse move", PlatformInput::MouseMove(MouseMoveEvent { position: at, ..Default::default() })),
        (
            "a press",
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position: at,
                modifiers: Modifiers::default(),
                click_count: 1,
                first_mouse: false,
            }),
        ),
        ("a scroll", PlatformInput::Scroll(ScrollEvent { position: at, delta: ScrollDelta::Lines(point(0., 1.)), ..Default::default() })),
        ("a key", PlatformInput::KeyDown(KeyDownEvent { keystroke: key, is_held: false, prefer_character_input: false })),
    ];
    for (case, input) in inputs {
        cx.update(|cx| {
            cx.set_global(Base { applied: Some(true) });
            cx.set_global(crate::motion::Met::default());
        });
        let mouse = !matches!(input, PlatformInput::KeyDown(_));
        let (seen, met) = cx
            .update_window(w, |_, window, cx| {
                base_hears(false, cx);
                assert!(!cx.reduce_motion(), "{case}: Base wrote");
                window.refresh();
                window.dispatch_event(input, cx);
                (cx.reduce_motion(), cx.global::<crate::motion::Met>().0)
            })
            .expect("the window");
        assert!(seen, "{case}: the pin's flag, the input handled");
        if mouse {
            assert_eq!(met, Some(true), "{case}: an element's handler met the pin's flag");
        }
        settle(cx, w, 4);
        assert_eq!((level_now(cx), kit_reduces(cx)), (Level::Reduced, true), "{case}: and after");
    }
}

// ── the app's adapter ─────────────────────────────────────────────────

/// The portal's answer read as it means it: `ReadOne`'s `1` and `0`;
/// `ReadOne` failing, the older `Read`'s variant in a variant. Both
/// failing, or `ReadOne`'s value not a reading: nothing read, the word
/// before kept, and `Read` not asked after a `ReadOne` that answered.
/// Nothing pinned, the kit's flag is the word. Red on `63f4f4f`: none
/// (the adapter was there, never driven); a mutant of it is.
#[gpui_kit::test]
fn the_portals_answer_is_read_as_it_means_it(cx: &mut TestAppContext) {
    let pg = page(cx, "motion-portal-read", NARROW);
    let w = pg.w;
    let cases = [
        ("ReadOne 1", Some(V::U32(1)), None, Some(true), &["ReadOne"][..]),
        ("ReadOne 0", Some(V::U32(0)), None, Some(false), &["ReadOne"]),
        ("Read's variant in a variant", None, Some(Some(V::Nested(1))), Some(true), &["ReadOne", "Read"]),
        ("both failing", None, Some(None), None, &["ReadOne", "Read"]),
        ("ReadOne's value not a reading", Some(V::Str("1")), None, None, &["ReadOne"]),
    ];
    for (case, one, read, want, asked) in cases {
        fresh(cx);
        let before = !want.unwrap_or(false);
        cx.update(|cx| crate::motion::os_reading(before, cx));
        let portal = Fake::default();
        portal.reply("ReadOne", one);
        if let Some(r) = read {
            portal.reply("Read", r);
        }
        follow(cx, &portal);
        settle(cx, w, 4);
        assert_eq!(portal.asked(), asked, "{case}: asked");
        let word = want.unwrap_or(before);
        assert_eq!((heard(cx), kit_reduces(cx)), (Some(word), word), "{case}: the OS's word");
    }
}

/// The portal's changes: the motion key's followed; another key, another
/// namespace, a body of another shape, a value not a reading change
/// nothing, and the next change of the key is still followed. Red on
/// `63f4f4f`: none; a mutant of the adapter is.
#[gpui_kit::test]
fn the_portals_changes_of_the_motion_key_alone_are_followed(cx: &mut TestAppContext) {
    let pg = page(cx, "motion-portal-changes", NARROW);
    let w = pg.w;
    fresh(cx);
    let portal = Fake::default();
    portal.reply("ReadOne", Some(V::U32(0)));
    follow(cx, &portal);
    assert_eq!(heard(cx), Some(false), "the first reading");
    let cases = [
        ("the key: 1", Some((NAMESPACE, KEY, V::U32(1))), true),
        ("another key", Some((NAMESPACE, "color-scheme", V::U32(0))), true),
        ("another namespace", Some(("org.gnome.desktop.interface", KEY, V::U32(0))), true),
        ("a body of another shape", None, true),
        ("a value not a reading", Some((NAMESPACE, KEY, V::Str("0"))), true),
        ("the key: 0", Some((NAMESPACE, KEY, V::U32(0))), false),
    ];
    for (case, body, want) in cases {
        portal.signal(body);
        settle(cx, w, 4);
        assert_eq!((heard(cx), kit_reduces(cx)), (Some(want), want), "{case}");
    }
}

/// Listening first: the first read's reply, then a change signalled
/// before the follower has taken the reply (their order on the bus): the
/// change is followed. Read first and listening after, it is lost. Red on
/// `63f4f4f`: none; a mutant of the adapter is.
#[gpui_kit::test]
fn a_change_just_after_the_first_reply_is_followed(cx: &mut TestAppContext) {
    let (pg, portal) = launch(cx, "motion-portal-race");
    assert_eq!(portal.asked(), ["ReadOne"], "asked, its reply out");
    assert_eq!(heard(cx), None, "nothing read yet");
    portal.reply("ReadOne", Some(V::U32(0)));
    portal.signal(Some((NAMESPACE, KEY, V::U32(1))));
    settle(cx, pg.w, 4);
    assert_eq!((heard(cx), kit_reduces(cx)), (Some(true), true), "the change after the reply");
}

/// No portal (no session bus, no Settings interface): nothing asked,
/// nothing read; the level and the kit's flag as Base left them. Red on
/// `63f4f4f`: none; a mutant of the adapter is.
#[gpui_kit::test]
fn no_portal_leaves_the_kits_word(cx: &mut TestAppContext) {
    let pg = page(cx, "motion-portal-none", NARROW);
    fresh(cx);
    cx.update(|cx| base_hears(true, cx));
    let portal = Fake::absent();
    follow(cx, &portal);
    settle(cx, pg.w, 4);
    assert!(portal.asked().is_empty(), "nothing asked: {:?}", portal.asked());
    assert_eq!(heard(cx), None, "nothing read");
    assert_eq!((level_now(cx), kit_reduces(cx)), (Level::Reduced, true), "Base's word");
}
