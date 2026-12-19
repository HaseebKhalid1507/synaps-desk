//! `control_route`'s reading of a call and its refusals (D2a-3): each
//! routed verb's args as its Spec takes them, what's `bad_params` and
//! why, the verbs not routed yet, and every refusal of the desk's as the
//! wire says it.

use cards_spec::control::frame::{Cmd, DeskCall, Failure};
use cards_spec::control::target::Target;
use cards_spec::control::{BootTag, Clock, Code, Fault, GrantId, PaneId as Pid, RequestId, Why};
use serde_json::{Value, json};

use super::{Asked, OPEN, SIDES, asked, refused};
use crate::commands::{Kind, SPECS};
use crate::control::policy::{self, Refusal};
use crate::control::{self as desk, To};
use crate::split::Side;

fn p(n: u64) -> Pid {
    Pid::new(n).unwrap()
}

/// A call of `cmd` with `args`, aimed at `target`.
fn of(cmd: &str, args: Value, target: Value) -> DeskCall {
    DeskCall {
        request_id: RequestId::mint(Clock { boot: BootTag::parse("9c41d2e0").unwrap(), ms: 5 }, [1; 16]),
        target: (!target.is_null()).then(|| serde_json::from_value::<Target>(target).unwrap()),
        cmd: Cmd::parse(cmd).unwrap(),
        args: args.as_object().unwrap().clone(),
        if_rev: None,
        wait_ms: 0,
        deadline_ms: 1_000,
        window: cards_spec::control::WindowId::new(1).unwrap(),
        grant: GrantId::mint([3; 8]),
        peer_pid: None,
    }
}

/// §3.1, §3.5: the CLI's words, `--args` by name and `--pane` all reach
/// the same reading; what isn't given is the default.
#[test]
fn each_routed_verb_reads_its_spec() {
    let none = Value::Null;
    let pane = |n: &str| json!({ "pane": n });
    let cases: Vec<(&str, Value, Value, Asked)> = vec![
        ("pane.split", json!({}), none.clone(), Asked::PaneSplit { pane: None, side: None }),
        ("pane.split", json!({ "side": "right" }), none.clone(), Asked::PaneSplit { pane: None, side: Some(Side::Right) }),
        ("pane.split", json!({ "side": "down" }), pane("p2"), Asked::PaneSplit { pane: Some(p(2)), side: Some(Side::Down) }),
        ("pane.split", json!({ "pane": "p2" }), none.clone(), Asked::PaneSplit { pane: Some(p(2)), side: None }),
        ("pane.split", json!({ "pane": "p2" }), pane("p2"), Asked::PaneSplit { pane: Some(p(2)), side: None }),
        ("pane.close", json!({ "_": ["p3"] }), none.clone(), Asked::PaneClose { pane: p(3) }),
        ("pane.close", json!({ "pane": "p3" }), none.clone(), Asked::PaneClose { pane: p(3) }),
        ("pane.close", json!({}), pane("p3"), Asked::PaneClose { pane: p(3) }),
        ("pane.close", json!({ "_": ["p3"] }), pane("p3"), Asked::PaneClose { pane: p(3) }),
        ("panel.set", json!({ "rail": "open" }), none.clone(), Asked::PanelSet { rail: Some(true), right: None }),
        ("panel.set", json!({ "right": "closed" }), none.clone(), Asked::PanelSet { rail: None, right: Some(false) }),
        ("panel.set", json!({ "rail": "closed", "right": "open" }), none.clone(), Asked::PanelSet { rail: Some(false), right: Some(true) }),
        ("panel.set", json!({}), none.clone(), Asked::PanelSet { rail: None, right: None }),
        ("scroll.to", json!({ "_": ["top"] }), none.clone(), Asked::ScrollTo { pane: None, to: To::Top }),
        ("scroll.to", json!({ "_": ["bottom"] }), pane("p4"), Asked::ScrollTo { pane: Some(p(4)), to: To::Bottom }),
        ("scroll.to", json!({ "to": "item:42", "pane": "p4" }), none.clone(), Asked::ScrollTo { pane: Some(p(4)), to: To::Item(42) }),
        ("scroll.to", json!({ "_": ["item:0"] }), none.clone(), Asked::ScrollTo { pane: None, to: To::Item(0) }),
        ("scroll.to", json!({ "_": [format!("item:{}", u64::MAX)] }), none.clone(), Asked::ScrollTo { pane: None, to: To::Item(u64::MAX) }),
        // `--showing` is the relay's: the desk and window it picked.
        ("panel.set", json!({ "rail": "open" }), json!({ "showing": "zero-17664" }), Asked::PanelSet { rail: Some(true), right: None }),
    ];
    for (cmd, args, target, want) in cases {
        let got = asked(&of(cmd, args.clone(), target.clone()));
        assert_eq!(got, Ok(want), "{cmd} {args} at {target}");
    }
}

/// What the Spec doesn't take is `bad_params`, saying what to fix.
#[test]
fn bad_params_say_what_to_fix() {
    let none = Value::Null;
    let cases: Vec<(&str, Value, Value, &str)> = vec![
        ("pane.split", json!({ "nope": 1 }), none.clone(), "nope: not an arg of pane.split (synaps-desk help pane.split)"),
        ("pane.split", json!({ "_": ["p2"] }), none.clone(), "pane.split: too many positional words"),
        ("pane.close", json!({ "_": ["p3", "p4"] }), none.clone(), "pane.close: too many positional words"),
        ("pane.close", json!({ "_": ["p3"], "pane": "p3" }), none.clone(), "pane: given twice"),
        ("pane.close", json!({ "_": "p3" }), none.clone(), "_: the positional words, a list"),
        ("pane.close", json!({}), none.clone(), "pane.close takes <pane>"),
        ("pane.close", json!({ "_": ["3"] }), none.clone(), "pane: \"3\" isn't a pane (p<n>: state names them)"),
        ("pane.close", json!({ "_": [3] }), none.clone(), "pane: a word"),
        ("pane.split", json!({ "pane": "p2" }), json!({ "pane": "p3" }), "pane: given twice, as two panes"),
        ("panel.set", json!({ "rail": "open" }), json!({ "pane": "p1" }), "panel.set takes no --pane"),
        ("pane.split", json!({}), json!({ "tab": "t1" }), "pane.split takes no --tab"),
        ("pane.split", json!({ "side": "left" }), none.clone(), "side: right or down"),
        ("pane.split", json!({ "side": true }), none.clone(), "side: a word"),
        ("panel.set", json!({ "rail": "shut" }), none.clone(), "rail: open or closed"),
        ("panel.set", json!({ "right": "opened" }), none.clone(), "right: open or closed"),
        ("scroll.to", json!({}), none.clone(), "scroll.to takes <to>"),
        ("scroll.to", json!({ "_": ["middle"] }), none.clone(), "to: top, bottom or item:<id>"),
        ("scroll.to", json!({ "_": ["item:"] }), none.clone(), "to: top, bottom or item:<id>"),
        ("scroll.to", json!({ "_": ["item:+1"] }), none.clone(), "to: top, bottom or item:<id>"),
        ("scroll.to", json!({ "_": ["item:1x"] }), none.clone(), "to: top, bottom or item:<id>"),
        ("scroll.to", json!({ "_": ["item:18446744073709551616"] }), none.clone(), "to: top, bottom or item:<id>"),
        ("scroll.to", json!({ "_": ["Top"] }), none.clone(), "to: top, bottom or item:<id>"),
    ];
    for (cmd, args, target, message) in cases {
        let got = asked(&of(cmd, args.clone(), target.clone()));
        assert_eq!(got, Err(Failure::new(Fault::plain(Code::BadParams), message)), "{cmd} {args} at {target}");
    }
}

/// The navigation path's verbs wait for D2b-2: each, its args as its Spec
/// takes them, is `unsupported: phase`.
#[test]
fn the_navigation_verbs_wait_for_their_phase() {
    for (cmd, args) in [
        ("session.open", json!({ "_": ["zero-17664"] })),
        ("tab.show", json!({ "next": true })),
        ("tab.close", json!({ "_": ["t7"] })),
        ("view.open", json!({ "_": ["usage"] })),
    ] {
        let got = asked(&of(cmd, args, Value::Null)).unwrap_err();
        assert_eq!(
            (got.fault, got.message),
            (Fault::with(Code::Unsupported, Why::Phase), format!("{cmd} comes in a later phase of the desk"))
        );
    }
}

/// The words read are the Spec's, so `commands` lists what's taken.
#[test]
fn the_words_are_the_specs() {
    let words = |cmd: &str, arg: &str| {
        let spec = SPECS.iter().find(|s| s.id == cmd).unwrap();
        match spec.args.iter().find(|a| a.name == arg).unwrap().kind {
            Kind::OneOf(w) => w.to_vec(),
            k => panic!("{cmd} {arg}: {k:?}"),
        }
    };
    assert_eq!(SIDES.map(|(w, _)| w).to_vec(), words("pane.split", "side"));
    assert_eq!(OPEN.map(|(w, _)| w).to_vec(), words("panel.set", "rail"));
    assert_eq!(OPEN.map(|(w, _)| w).to_vec(), words("panel.set", "right"));
    assert_eq!(words("scroll.to", "to"), ["top", "bottom", "item:<id>"]);
}

/// §3.5: every refusal of the desk's, on the wire: its code, its reason
/// where that code takes one, and a message that names the pane; each
/// reads back as the wire's.
#[test]
fn each_refusal_is_the_wires() {
    use cards_spec::control::Code as C;
    use cards_spec::control::Why as W;
    let busy = |why| Refusal::new(policy::Code::Busy, why);
    let cases: [(Refusal, Fault, &str); 18] = [
        (
            policy::FOCUSED_PANE,
            Fault::with(C::NotAllowed, W::FocusedPane),
            "p3 is the focused pane, the user's: name another with --pane, or split one off",
        ),
        (policy::NEEDS_YOU, Fault::with(C::Busy, W::NeedsYou), "what it changes needs the user (a prompt or a question): wait for them"),
        (policy::UNSENT_TEXT, Fault::with(C::Busy, W::UnsentText), "p3 holds text the user hasn't sent"),
        (
            busy(policy::GESTURE),
            Fault::with(C::Busy, W::Gesture),
            "the user is in the middle of something (a press, a drag, a menu, the palette, a flight)",
        ),
        (busy(policy::RESTORING), Fault::with(C::Busy, W::Restoring), "the window is still restoring its tabs"),
        (policy::LEASE, Fault::with(C::Busy, W::Pointer), "the user's pointer is over what it would change"),
        (policy::FOLD, Fault::with(C::Busy, W::Fold), "it would fold or unfold the split, or change which panes are drawn"),
        (
            desk::NO_ROOM,
            Fault::with(C::Busy, W::NoRoom),
            "no room: a pane would go under its minimum, or a side can't open without folding the other",
        ),
        (desk::FULL_PANES, Fault::plain(C::Full), "nine panes is the most a window has"),
        (
            desk::FULL_ATTACHMENTS,
            Fault::with(C::Full, W::Attachments),
            "agents hold as many chats released as they may: wait for them to land",
        ),
        (desk::NOT_FOUND, Fault::plain(C::NotFound), "p3 isn't open in this window: read state"),
        (desk::NO_ITEM, Fault::plain(C::NotFound), "that item isn't in p3's transcript"),
        (desk::NO_TAB, Fault::plain(C::NotFound), "that tab isn't in p3: read state"),
        (
            desk::NOT_LIVE,
            Fault::with(C::Unsupported, W::NotLive),
            "that chat isn't live in the daemon's list, nor open in another pane: list sessions",
        ),
        (desk::REVEALS_NOT_LIVE, Fault::with(C::Unsupported, W::RevealsNotLive), "closing that tab would show a chat that isn't live"),
        (desk::SPLIT_OFF, Fault::with(C::Unsupported, W::SplitOff), "split panes are off in this window's settings: ask the user"),
        (desk::NO_SIDE, Fault::plain(C::BadParams), "panel.set takes --rail, --right or both"),
        (desk::INTERNAL, Fault::plain(C::Internal), "the desk stopped a command an agent may not send; nothing of it was sent (audited)"),
    ];
    for (r, fault, message) in cases {
        let f = refused(r, Some(p(3)));
        assert_eq!((f.fault, f.message.as_str()), (fault, message), "{r:?}");
        assert_eq!(Failure::read(&f.to_json()), Ok(f.clone()), "{r:?}: the wire's");
    }
    assert_eq!(refused(desk::NOT_FOUND, None).message, "the pane isn't open in this window: read state", "no pane named");
}
