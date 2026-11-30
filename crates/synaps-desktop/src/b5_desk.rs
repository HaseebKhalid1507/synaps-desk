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
//!   pre-check ([`Draft::handing`]) and builds §3.3's message with `say`
//!   in its line 1 (below), which carries the notices that ride
//!   ([`Carry::HandBack`]). The reply is a `send`'s. Delivery isn't tracked
//!   here (D8b's memo): the eval reads what reached the agent from the
//!   history.
//!
//! **The say.** The protocol hands the edit back *with* `say` ("Go ahead
//! with the plan as I left it."), in the one message: an edit is admitted
//! only if all of the message is its two lines and its notices (§3.3), so
//! the say can't be a line of its own, before or after. It goes in line 1,
//! the line for people, as the first piece of its summary, before the
//! pieces of what changed:
//!
//! ```text
//! [block reserve edited r1] Reservations → Go ahead with the plan as I left it. · add “Also add `Loans.queue(isbn)`: the …
//! ```
//!
//! **Never cut.** Line 1 cuts each piece at 40 characters and itself at 200
//! (§3.3, [`message::build`]), so a say is at most one piece,
//! [`SAY_MAX`]; and it leads the pieces, so the line's cut can only fall in
//! what changed after it, never in the say (line 1 to the say's end is at
//! most 171 characters: checked as the code is built). A say is taken
//! trimmed, and refused, with why, if it is past [`SAY_MAX`], blank, or
//! not one line of plain text (one [`ui_sanitize`] would change: a line
//! break, a tab, a control or invisible character), before anything
//! rides. Line 2, the edit itself, is as the desk builds it.
//!
//! **The file** is `block-desires.json` in `--state DIR` (kept), else in a
//! folder of this process's own, removed at its end; owned (its lock) as
//! the app owns its own, and written on the blocks' writer, each write
//! waited for before the reply.

use std::fmt::Write as _;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cards_spec::block::message;
use cards_spec::block::{Generation, ItemId, Ref};
use cards_spec::board::{Board, State};
use cards_spec::{Lines, ui_sanitize};
use serde_json::{Value, json};
use synaps_client::blocks::Body;

use crate::blockfiles::{self, Stopped, Writer};
use crate::desires::{self, Ask, Carry, Desires, Done, Landed, Refused, Ride, Riding};
use crate::drafts::{Draft, Drafts, Intents};

/// The protocol spoken.
pub(crate) const PROTOCOL: &str = "b5-desk/1";
/// What does the work (a real run takes a desk whose `impl` names D6b,
/// and D8 for a hand-back).
pub(crate) const IMPL: &str = "synaps-desk D6b+D8 (desires::Desires; drafts::Draft: take, edit, pre-check, message)";
/// The commit it was built from, if the build said (`SYNAPS_DESK_COMMIT`).
pub(crate) const COMMIT: Option<&str> = option_env!("SYNAPS_DESK_COMMIT");
/// A hand-back's `say`, at most (module docs, "The say"): one piece of
/// line 1's summary, which §3.3 cuts at this.
pub(crate) const SAY_MAX: usize = cards_spec::SUMMARY_PIECE_MAX;
// Line 1 up to the say's end, at its longest, fits the line: the cut at
// 200 never reaches the say. The name is the title, or the id with none; a
// card's ref (`card:` and 7) is shorter than a block's id; " → " counted
// in bytes, more than its characters.
const _: () = assert!(
    "[block ".len()
        + cards_spec::block::BLOCK_ID_MAX
        + " edited r".len()
        + (cards_spec::block::REVISIONS_MAX.ilog10() + 1) as usize
        + "] ".len()
        + cards_spec::block::TITLE_MAX
        + " → ".len()
        + SAY_MAX
        <= message::EDIT_LINE_MAX
);
/// Carriers remembered as sent, at most (the desk's `SENT_MAX`).
const SENT_MAX: usize = crate::rail_wishes::SENT_MAX;

/// A message sent with notices on it: in flight until the history grows
/// past it, or it is lost.
struct Sent {
    carrier: u64,
    conv: String,
    /// The history's messages when it went.
    history: usize,
}

/// A history's board: its generation, as drawn, and bound.
struct Drawn {
    generation: Generation,
    view: State,
    bound: State,
}

/// The board of `history` (module docs); none for an empty one.
fn board(history: &[Value]) -> Option<Drawn> {
    if history.is_empty() {
        return None;
    }
    let (b, events) = Board::of_history(history);
    Some(Drawn { generation: b.generation(), view: b.view(&events), bound: b.bound(&events) })
}

fn refused(why: impl Into<String>) -> Value {
    json!({"ok": false, "refused": why.into()})
}

/// A request's conversation and history.
fn args(req: &Value) -> Result<(&str, &[Value]), Value> {
    let conv = req.get("conversation").and_then(Value::as_str).ok_or_else(|| refused("no conversation"))?;
    let history = req.get("history").and_then(Value::as_array).ok_or_else(|| refused("no history"))?;
    Ok((conv, history))
}

fn notices(ride: &Ride) -> Value {
    ride.notices.iter().map(|(id, seen, v)| json!([id.to_string(), seen.as_str(), v])).collect()
}

/// The desk's side of the eval (module docs).
pub(crate) struct Adapter {
    desires: Desires,
    writer: Arc<Writer>,
    sent: Vec<Sent>,
    greeted: bool,
}

impl Adapter {
    /// The desk on `dir`'s `block-desires.json`, its lock taken now and its
    /// sweep run.
    pub(crate) fn open(dir: &Path) -> Self {
        let path = dir.join(desires::FILE);
        let owner = blockfiles::own(&path);
        let mut a = Adapter { desires: Desires::open(Some((path, owner))), writer: Writer::start(), sent: Vec::new(), greeted: false };
        a.pump();
        a
    }

    /// Every write memory asks for, run on the writer and waited for, as
    /// the app's `pump_wishes` hands them over: what landed.
    fn pump(&mut self) -> Vec<Landed> {
        let mut out = Vec::new();
        while let Some(w) = self.desires.next_write() {
            let landed = match self.writer.run(move || w.run()) {
                Ok(done) => match done.recv_blocking() {
                    Ok(l) => self.desires.landed(l),
                    Err(_) => self.desires.writer_lost("its writer stopped"),
                },
                Err(Stopped(why)) => self.desires.writer_lost(&why),
            };
            out.extend(landed);
        }
        out
    }

    /// The writer's last writes, waited for.
    pub(crate) fn close(&mut self) {
        self.pump();
        self.writer.shutdown();
    }

    /// One request line: its reply.
    pub(crate) fn line(&mut self, line: &str) -> Value {
        let req: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => return refused(format!("not a {PROTOCOL} request: {e}")),
        };
        let Some(op) = req.get("op").and_then(Value::as_str) else { return refused(format!("not a {PROTOCOL} request: no op")) };
        if op == "hello" {
            return self.hello(&req);
        }
        if !self.greeted {
            return refused(format!("hello first: {PROTOCOL}"));
        }
        let reply = match op {
            "dismiss" => self.wish(&req, true),
            "show" => self.wish(&req, false),
            "send" => self.send(&req),
            "settle" => self.settle(&req),
            "hand_back" => self.hand_back(&req),
            other => Err(refused(format!("no op {other:?} in {PROTOCOL}"))),
        };
        reply.unwrap_or_else(|r| r)
    }

    fn hello(&mut self, req: &Value) -> Value {
        match req.get("protocol").and_then(Value::as_str) {
            Some(PROTOCOL) => {
                self.greeted = true;
                json!({"ok": true, "protocol": PROTOCOL, "impl": IMPL, "commit": COMMIT})
            }
            other => {
                let asked = other.map_or_else(|| "no protocol".to_string(), |p| format!("{p:?}"));
                json!({"ok": false, "protocol": PROTOCOL, "refused": format!("{asked} isn't spoken here: {PROTOCOL} is")})
            }
        }
    }

    /// A click on block `id`: dismiss it, or show it again.
    fn wish(&mut self, req: &Value, dismiss: bool) -> Result<Value, Value> {
        let (conv, history) = args(req)?;
        let id = req.get("id").and_then(Value::as_str).ok_or_else(|| refused("no id"))?;
        let d = board(history).ok_or_else(|| refused(format!("no block {id} on the board: the history is empty")))?;
        let r = Ref::parse(id).ok_or_else(|| refused(format!("{id:?} isn't a block's id")))?;
        if d.view.block(&r).is_none() {
            return Err(refused(format!("no block {id} on the board")));
        }
        let Ref::Block(id) = r else { return Err(refused(format!("{id}: a card's block is no desire's"))) };
        let shared = d.view.visibility();
        let asked = if dismiss {
            self.desires.dismiss(conv, &d.generation, &id, shared)
        } else {
            self.desires.show(conv, &d.generation, &id, shared)
        };
        match asked.map_err(|Refused(why)| refused(why))? {
            Ask::Unchanged => Ok(json!({"ok": true, "unchanged": true})),
            Ask::Saving => {
                let ticket = self.desires.queued(conv, &d.generation, &id);
                let done = self.pump().into_iter().find_map(|l| match l {
                    Landed::Wish { ticket: t, done, .. } if Some(t) == ticket => Some(done),
                    _ => None,
                });
                match done {
                    Some(Ok(Done::Wished(v))) => Ok(json!({"ok": true, "version": v})),
                    Some(Ok(Done::Cancelled)) => Ok(json!({"ok": true, "cancelled": true})),
                    Some(Err(Refused(why))) => Err(refused(why)),
                    None => Err(refused("its write never landed")),
                }
            }
        }
    }

    fn send(&mut self, req: &Value) -> Result<Value, Value> {
        let (conv, history) = args(req)?;
        let body = req.get("body").and_then(Value::as_str).ok_or_else(|| refused("no body"))?;
        let how = match req.get("carry").and_then(Value::as_str) {
            Some("submit") => Carry::Submit,
            Some("steer") => Carry::Steer,
            Some("answer") => Carry::Answer,
            other => return Err(refused(format!("no carry {other:?}: submit, steer or answer"))),
        };
        self.ride(conv, history, body, how)
    }

    /// `body` as it goes `how`, with what rides it; its carrier kept as
    /// sent.
    fn ride(&mut self, conv: &str, history: &[Value], body: &str, how: Carry) -> Result<Value, Value> {
        let ride = match board(history) {
            None => Ride { text: body.to_string(), carrier: None, notices: Vec::new() },
            Some(d) => match self.desires.ride(conv, &d.generation, d.view.visibility(), body, how).map_err(|Refused(why)| refused(why))? {
                Riding::Go(r) => r,
                Riding::Wait(t) => self
                    .pump()
                    .into_iter()
                    .find_map(|l| match l {
                        Landed::Send { ticket, ride } if ticket == t => Some(ride),
                        _ => None,
                    })
                    .ok_or_else(|| refused("its notices' write never landed"))?,
            },
        };
        if let Some(carrier) = ride.carrier {
            self.sent.push(Sent { carrier, conv: conv.to_string(), history: history.len() });
            if self.sent.len() > SENT_MAX {
                self.sent.remove(0);
            }
        }
        Ok(json!({"text": ride.text, "notices": notices(&ride), "ticket": ride.carrier}))
    }

    fn settle(&mut self, req: &Value) -> Result<Value, Value> {
        let (conv, history) = args(req)?;
        let lost: Vec<u64> = match req.get("lost") {
            None => Vec::new(),
            Some(Value::Array(l)) => l.iter().map(Value::as_u64).collect::<Option<_>>().ok_or_else(|| refused("lost: tickets, as sent"))?,
            Some(_) => return Err(refused("lost: a list of tickets")),
        };
        for carrier in lost {
            self.desires.lost(carrier);
        }
        let mut feedback = Vec::new();
        if let Some(d) = board(history) {
            // In flight: sent here, and the history not grown since (the
            // turn is over: the eval settles at its end).
            let in_flight: Vec<u64> =
                self.sent.iter().filter(|s| s.conv == conv && history.len() <= s.history).map(|s| s.carrier).collect();
            self.sent.retain(|s| s.conv != conv || in_flight.contains(&s.carrier));
            feedback = self.desires.settle(conv, &d.generation, d.view.visibility(), &in_flight);
        }
        self.pump();
        let feedback: Vec<Value> = feedback.iter().map(|(id, f)| json!([id.to_string(), f.text()])).collect();
        Ok(json!({"ok": true, "feedback": feedback}))
    }

    /// D8: block `id` taken, edited as `edit` says, handed back.
    fn hand_back(&mut self, req: &Value) -> Result<Value, Value> {
        let (conv, history) = args(req)?;
        let id = req.pointer("/block/id").and_then(Value::as_str).ok_or_else(|| refused("no block id"))?;
        let d = board(history).ok_or_else(|| refused(format!("no block {id} on the board: the history is empty")))?;
        let r = Ref::parse(id).ok_or_else(|| refused(format!("{id:?} isn't a block's id")))?;
        let b = d.bound.block(&r).ok_or_else(|| refused(format!("no block {id} on the bound board")))?;
        let mut drafts = Drafts::default();
        let draft = drafts.take(conv, &Arc::new(b.clone()), d.generation).map_err(refused)?;
        make_edit(draft, req.get("edit")).map_err(refused)?;
        let say = say_of(req).map_err(refused)?;
        let (edit, mut l1) = draft.handing(&d.bound).map_err(refused)?;
        l1.pieces.insert(0, say);
        let body = message::build(&edit, &l1.summary()).map_err(|e| refused(e.to_string()))?;
        self.ride(conv, history, &body, Carry::HandBack)
    }
}

/// A hand-back's `say`, as line 1 carries it (module docs, "The say"), or
/// why it can't.
fn say_of(req: &Value) -> Result<String, String> {
    let say = req.get("say").and_then(Value::as_str).ok_or("no say: a hand-back goes with what the user says")?.trim();
    if say.is_empty() {
        return Err("say is blank: a hand-back goes with what the user says".into());
    }
    if ui_sanitize(say, Lines::Single) != say {
        return Err(format!("say {say:?} isn't one line of plain text: line 1 carries it as typed"));
    }
    let n = say.chars().count();
    if n > SAY_MAX {
        return Err(format!("say is {n} characters: line 1 carries one of at most {SAY_MAX} whole (§3.3 cuts a summary piece there)"));
    }
    Ok(say.to_string())
}

/// The task's one edit (`desk.py`'s `hand_back`) made on `d`.
fn make_edit(d: &mut Draft, edit: Option<&Value>) -> Result<(), String> {
    let one = edit.and_then(Value::as_object).filter(|e| e.len() == 1).and_then(|e| e.iter().next());
    let Some((what, v)) = one else { return Err("one edit: append_step, append_text or keep".into()) };
    let not = |kind: &str| format!("block {} is a {}, not a {kind}", d.id, d.base_block.kind.as_str());
    match (what.as_str(), v.as_str()) {
        ("append_step", Some(label)) => {
            let Intents::Plan(p) = &d.intents else { return Err(not("plan")) };
            let last: Option<ItemId> = p.order.last().cloned();
            let id = crate::draft_view::mint(d);
            d.add(last.as_ref(), id, label).map_err(str::to_string)
        }
        ("append_text", Some(more)) => {
            let Body::Note(n) = &d.base_block.body else { return Err(not("note")) };
            let text = format!("{}{more}", n.text);
            d.note(false, &text).map_err(str::to_string)
        }
        ("keep", Some("all")) => {
            let Body::Diff(diff) = &d.base_block.body else { return Err(not("diff")) };
            let hunks: Vec<ItemId> = diff.hunks.iter().map(|h| h.id.clone()).collect();
            hunks.iter().try_for_each(|h| d.hunk(h, true)).map_err(str::to_string)
        }
        _ => Err(format!("no edit {what:?} {v}: append_step, append_text or keep \"all\"")),
    }
}

/// `json` with every character past ASCII escaped (`\uXXXX`): the same
/// JSON, readable whatever the reader's encoding.
fn ascii(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    for c in json.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut units = [0u16; 2];
            for u in c.encode_utf16(&mut units) {
                let _ = write!(out, "\\u{u:04x}");
            }
        }
    }
    out
}

/// Each line of `input` a request, its reply a line of `out`, in order,
/// until `input` ends.
pub(crate) fn serve(a: &mut Adapter, input: impl BufRead, mut out: impl std::io::Write) -> std::io::Result<()> {
    for line in input.split(b'\n') {
        let line = line?;
        let reply = match std::str::from_utf8(&line) {
            Ok(text) => a.line(text),
            Err(e) => refused(format!("not a {PROTOCOL} request: {e}")),
        };
        writeln!(out, "{}", ascii(&reply.to_string()))?;
        out.flush()?;
    }
    Ok(())
}

/// A folder of this process's own, this user's only.
fn fresh() -> std::io::Result<PathBuf> {
    let base = std::env::temp_dir();
    let mut n = 0u32;
    loop {
        let d = base.join(format!("synaps-b5-desk-{}-{n}", std::process::id()));
        // 0700 where the mode is the OS's; elsewhere the folder is the
        // temp folder's, this user's.
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut b = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        match b.create(&d) {
            Ok(()) => return Ok(d),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
            Err(e) => return Err(e),
        }
    }
}

/// `synaps-desktop --b5-desk [--state DIR]`: the exit code.
pub(crate) fn main(mut args: impl Iterator<Item = String>) -> i32 {
    let mut state = None;
    while let Some(a) = args.next() {
        match (a.as_str(), args.next()) {
            ("--state", Some(d)) => state = Some(PathBuf::from(d)),
            _ => {
                eprintln!("usage: synaps-desktop --b5-desk [--state DIR]");
                return 2;
            }
        }
    }
    let (dir, own) = match state {
        Some(d) => (d, false),
        None => match fresh() {
            Ok(d) => (d, true),
            Err(e) => {
                eprintln!("b5-desk: no folder for its file ({e})");
                return 1;
            }
        },
    };
    let mut a = Adapter::open(&dir);
    let served = serve(&mut a, std::io::stdin().lock(), std::io::stdout().lock());
    a.close();
    drop(a);
    if own {
        let _ = std::fs::remove_dir_all(&dir);
    }
    match served {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("b5-desk: {e}");
            1
        }
    }
}

#[cfg(test)]
#[path = "b5_desk_tests.rs"]
mod tests;
