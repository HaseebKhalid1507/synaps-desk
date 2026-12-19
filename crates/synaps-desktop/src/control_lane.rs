//! App control's lane, the registry glue (D2a): what the lane's desk side
//! (`synaps_client::control`) asks of the registry ([`crate::commands`]):
//! what a `cmd` is, the `commands` read, and which arg values are the
//! registry's own words, shown verbatim in the audit (every other free text
//! is its length only, §4.6). The window's `state` and `rev`, and the lane
//! wired into the window, come with D2a-2; the verbs' `run` with D2b.

// D2a-2 wires these into the window's turn.
#![cfg_attr(not(test), allow(dead_code, reason = "app-control D2a-2: the lane wired into the window reads these"))]

use serde_json::Value;
use synaps_client::control::Known;

use crate::commands::{Effects, Kind, SPECS, Spec, listing};

/// What the registry says `cmd` is: a read, an agent verb, the user's
/// alone, or nothing it knows.
pub(crate) fn known(cmd: &str) -> Known {
    SPECS.iter().find(|s| s.id == cmd).map_or(Known::Unknown, kind)
}

/// A Spec's kind: the user's alone if it says so or has no agent
/// version; else a read if it only reads; else an agent verb.
fn kind(s: &Spec) -> Known {
    if s.effects.has(Effects::USER_ONLY) || s.agent.is_none() {
        Known::UserOnly
    } else if s.effects == Effects::READ {
        Known::Read
    } else {
        Known::Agent
    }
}

/// The `commands` read: the registry as `fixtures/commands.json` gives it;
/// without `--all`, the Specs an agent may run. D2b's plans add each one's
/// `off` for the target.
pub(crate) fn commands(all: bool) -> Value {
    pick(listing(), all)
}

/// A listing's Specs: all of them, or those with an agent version.
fn pick(listing: Value, all: bool) -> Value {
    let Value::Array(specs) = listing else { unreachable!("the listing is an array") };
    Value::Array(specs.into_iter().filter(|s| all || !s["agent"].is_null()).collect())
}

/// `value` is one of `cmd`'s `arg`'s enum words.
pub(crate) fn verbatim(cmd: &str, arg: &str, value: &str) -> bool {
    let Some(spec) = SPECS.iter().find(|s| s.id == cmd) else { return false };
    spec.args.iter().any(|a| a.name == arg && matches!(a.kind, Kind::OneOf(words) if words.contains(&value)))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use cards_spec::control::frame::{Cmd, DaemonLife, DeskCall, Failure};
    use cards_spec::control::{BootTag, Clock, Code, DeskId, Fault, GrantId, RelayBoot, RequestId, Why, WindowId};
    use serde_json::{Map, Value, json};
    use synaps_client::control::{Desk, Fences, Known, Reads, ToDesk};

    use crate::commands::{AgentVariant, Effects, Spec};

    struct Registry;

    impl Reads for Registry {
        fn known(&self, cmd: &str) -> Known {
            super::known(cmd)
        }

        fn rev(&mut self, _: WindowId) -> u64 {
            1
        }

        fn state(&self, _: WindowId, _: &Map<String, Value>) -> Result<Value, Failure> {
            Err(Failure::new(Fault::with(Code::Unsupported, Why::Phase), "D2a-2"))
        }

        fn commands(&self, _: WindowId, all: bool) -> Value {
            super::commands(all)
        }

        fn verbatim(&self, cmd: &str, arg: &str, value: &str) -> bool {
            super::verbatim(cmd, arg, value)
        }
    }

    /// Every kind, on Specs of the test's own (today's registry has no
    /// user-only Spec, and every Spec has an agent version).
    #[test]
    fn a_specs_kind_is_its_effects_and_agent_version() {
        let spec = |effects, agent: Option<Effects>| Spec {
            id: "x.y",
            title: "",
            summary: "",
            args: &[],
            effects,
            agent: agent.map(|effects| AgentVariant { effects, how: "" }),
            rows: &[],
        };
        assert_eq!(super::kind(&spec(Effects::READ, Some(Effects::READ))), Known::Read);
        assert_eq!(super::kind(&spec(Effects::LAYOUT, Some(Effects::LAYOUT))), Known::Agent);
        assert_eq!(super::kind(&spec(Effects::LAYOUT.and(Effects::USER_ONLY), Some(Effects::LAYOUT))), Known::UserOnly);
        assert_eq!(super::kind(&spec(Effects::READ.and(Effects::USER_ONLY), Some(Effects::READ))), Known::UserOnly);
        assert_eq!(super::kind(&spec(Effects::LAYOUT, None)), Known::UserOnly, "no agent version");
        assert_eq!(super::kind(&spec(Effects::READ, None)), Known::UserOnly);
        let listing = json!([{ "id": "a", "agent": { "how": "" } }, { "id": "b", "agent": null }]);
        assert_eq!(super::pick(listing.clone(), true), listing);
        assert_eq!(super::pick(listing, false), json!([{ "id": "a", "agent": { "how": "" } }]), "an agent's: those it may run");
    }

    #[test]
    fn the_registry_says_what_each_command_is() {
        assert_eq!(super::known("pane.split"), Known::Agent);
        assert_eq!(super::known("session.open"), Known::Agent);
        for read in ["state", "commands", "log"] {
            assert_eq!(super::known(read), Known::Read, "{read}");
        }
        assert_eq!(super::known("chat.send"), Known::Unknown);
        assert!(super::verbatim("pane.split", "side", "right"));
        assert!(!super::verbatim("pane.split", "side", "left"), "not one of its words");
        assert!(!super::verbatim("pane.split", "pane", "right"), "another arg's kind");
        assert!(!super::verbatim("session.open", "chat", "zero-1"), "a chat's name is free text");
        assert!(!super::verbatim("nope", "side", "right"));
    }

    /// The lane's `commands` read, through the desk side's turn, is the
    /// registry's golden listing.
    #[test]
    fn the_commands_read_is_the_registry() {
        let golden: Value = serde_json::from_str(include_str!("../fixtures/commands.json")).unwrap();
        assert_eq!(super::commands(true), golden);
        let base = Instant::now();
        let life = DaemonLife { boot_id: "b-1".into(), generation: 2, pid: 41 };
        let mut desk = Desk::new(DeskId::mint([7; 16]), life, Arc::new(Fences::new()), base);
        let w1 = WindowId::new(1).unwrap();
        let grant: GrantId = desk.enable(w1, [3; 8]).unwrap();
        let call = DeskCall {
            request_id: RequestId::mint(Clock { boot: BootTag::parse("9c41d2e0").unwrap(), ms: 5 }, [1; 16]),
            target: None,
            cmd: Cmd::parse("commands").unwrap(),
            args: json!({ "all": true }).as_object().unwrap().clone(),
            if_rev: None,
            wait_ms: 0,
            deadline_ms: 1_000,
            window: w1,
            grant,
            peer_pid: None,
        };
        let msg = ToDesk::Call { conn: 1, id: 1, call: Box::new(call), relay_boot: RelayBoot::mint([2; 16]) };
        let r = desk.turn(base + Duration::from_millis(1), msg, &mut Registry).unwrap();
        assert_eq!(r.outcome.unwrap()["result"], golden);
        assert!(r.seal.is_some(), "sealed: dropped at the write if the grant ends first");
    }
}
