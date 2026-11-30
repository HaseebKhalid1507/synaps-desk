//! The B5 eval's desk (synaps-cards `eval/b5/desk.py`, `b5-desk/1`;
//! `docs/blocks.md` v1.3 §3.5, §3.2, §3.3; §8.2's D6 and D8 rows): what
//! this desk does to the messages the eval sends, done by this desk's own
//! code, no window. `synaps-desktop --b5-desk [--state DIR]` speaks it on
//! stdin and stdout: one JSON object per line each way, one reply per
//! line, in order (every line is a request; one that isn't is refused).
//!
//! - **`hello`** names the protocol, the code (`impl`: D6b and D8) and the
//!   commit it was built from (`SYNAPS_DESK_COMMIT` at the build, else
//!   null). Every other op is refused until a `hello` of `b5-desk/1`; a
//!   `hello` of any other version is refused.
//! - **The board** is the request's `history` folded by B2
//!   (`Board::of_history`), as the desk folds an attached history: drawn
//!   (and settled against) as the history's view, a take's on its bound
//!   board. An empty history has no board: nothing is clicked, and a
//!   message goes as typed (the desk's `wish_board` is `None` there).
//! - **`dismiss` and `show`** are the user's click on block `id`, a block
//!   on the board (a card's block is no desire's): [`Desires::dismiss`] and
//!   [`Desires::show`], then their write. `{"ok": true}` (with the
//!   desire's `version`, or `unchanged`: already drawn so; `cancelled`: a
//!   desire no notice went for, undone), or the desk's refusal.
//! - **`send`** is the user's message: [`Desires::ride`] on its `carry`
//!   (`submit`, `steer`, `answer`), the marks written first when the desk
//!   writes them first. `text` is what goes on the wire, `notices` what
//!   rides it, `ticket` its carrier (`null`: nothing rides).
//! - **`settle`** is the turn's end: each `lost` ticket's notices ride
//!   again ([`Desires::lost`]), then [`Desires::settle`] against the
//!   history, a carrier in flight as the desk counts one (sent on the
//!   conversation, and the history not grown since), and its `feedback`.
//! - **`hand_back`** (D8) takes block `id` on the bound board
//!   ([`Drafts::take`]), makes the task's one edit on the draft
//!   (`append_step`: a step after the last; `append_text`: the note's text
//!   with it appended; `keep: "all"`: every hunk kept), runs the
//!   pre-check ([`Draft::handing`]) and builds §3.3's message, which
//!   carries the notices that ride ([`Carry::HandBack`]). **`say` isn't
//!   carried** ([`SAY`]): an edit is admitted only if all of the message is
//!   its two lines and its notices (§3.3), so any other text would make it
//!   ordinary text. Delivery isn't tracked here (D8b's memo): the eval
//!   reads what reached the agent from the history.
//!
//! **The file** is `block-desires.json` in `--state DIR` (kept), else in a
//! folder of this process's own, removed at its end; owned (its lock) as
//! the app owns its own, and written on the blocks' writer, each write
//! waited for before the reply.

use std::io::BufRead;
use std::path::Path;

use serde_json::{Value, json};

/// The protocol spoken.
pub(crate) const PROTOCOL: &str = "b5-desk/1";
/// What does the work (stub: tests first).
pub(crate) const IMPL: &str = "synaps-desk (not yet)";
/// The commit it was built from, if the build said (`SYNAPS_DESK_COMMIT`).
pub(crate) const COMMIT: Option<&str> = option_env!("SYNAPS_DESK_COMMIT");
/// Why a hand-back's `say` isn't in its message.
pub(crate) const SAY: &str = "";

/// The desk's side of the eval (stub: every message plain, every op `ok`).
pub(crate) struct Adapter;

impl Adapter {
    pub(crate) fn open(_dir: &Path) -> Self {
        Adapter
    }

    pub(crate) fn close(&mut self) {}

    pub(crate) fn line(&mut self, line: &str) -> Value {
        let req: Value = serde_json::from_str(line).unwrap_or_default();
        match req["op"].as_str() {
            Some("send") => json!({"text": req["body"], "notices": [], "ticket": null}),
            _ => json!({"ok": true}),
        }
    }
}

pub(crate) fn serve(a: &mut Adapter, input: impl BufRead, mut out: impl std::io::Write) -> std::io::Result<()> {
    for line in input.split(b'\n') {
        let line = line?;
        writeln!(out, "{}", a.line(&String::from_utf8_lossy(&line)))?;
    }
    Ok(())
}

pub(crate) fn main(_args: impl Iterator<Item = String>) -> i32 {
    0
}

#[cfg(test)]
#[path = "b5_desk_tests.rs"]
mod tests;
