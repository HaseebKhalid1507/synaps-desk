//! A model of the pages lane, for R2b's cases (§7.2): pages in a map
//! ordered by id, deletion records ordered by `(at_ms, inc)`, a feed of the
//! last 256 changes, a wall clock the test sets, and a reply limit the test
//! lowers. For W27 to W29, a check the test passes or fails, and §1.4's
//! mark. It is a model and not the lane: E1 is the real one.
//!
//! Requests are queued as they are sent and answered when a reply is
//! delivered, one at a time, so a test's writes land between two replies.
//! A `wait` with nothing to say parks; it is answered when another request
//! is behind it (first), when the test times it out, or with what changed
//! by the time it is looked at again.

use std::collections::{BTreeMap, VecDeque};

use cards_spec::digest::Digest;
use cards_spec::page::PageId;
use cards_spec::page::call::{Call, Offer, parse_call};
use cards_spec::page::ids::{Conv, Inc};
use cards_spec::page::model::{Actor, Owner, Page};
use cards_spec::page::record::{Created, Ident, Kept, Saved};
use serde_json::{Value, json};

use crate::pages::reader::Conn;

/// A reply line's most, as the lane has it.
pub const MIB: usize = 1 << 20;

pub const WALL0: u64 = 1_796_400_000_000;

/// How a read of a page fails (§1.4), while it is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unread {
    /// The files aren't the page last checked: `unavailable`, and a mark.
    Mismatch,
    /// A record couldn't be read: `unavailable`, and a mark.
    Io,
}

/// A read's reply made wrong, once (W24, W26).
#[derive(Clone, Debug, PartialEq)]
pub enum Bad {
    /// `ident.inc` another incarnation's.
    Ident,
    /// The page another identity's: its owner another's.
    Page,
    /// The page another folder's: its id another's (its inc the same).
    PageId,
    /// The page another incarnation's (its id the same).
    PageInc,
    /// Kept values of another incarnation.
    Saved,
    /// The page at this `rev`.
    Rev(u64),
    /// `unavailable`: damaged.
    Unavailable,
    /// `unavailable`: a change stored, not read back.
    Stored,
}

#[derive(Clone, Debug)]
pub struct MPage {
    pub id: String,
    pub inc: Option<String>,
    pub rev: u64,
    pub state: &'static str,
    pub title: String,
    pub cwd: String,
    /// A chat's binding: its `cwd_given` (the row's third path).
    pub chat: Option<String>,
    pub text: String,
    pub kept: Option<String>,
    pub sgen: u64,
    pub updated_ms: u64,
    pub unread: Option<Unread>,
    pub mark: bool,
}

#[derive(Clone, Debug)]
pub struct MGone {
    pub id: String,
    pub inc: String,
    pub at_ms: u64,
    pub title: String,
    pub cwd: String,
    /// Being removed for good: counted in `gone_n`, and not a row.
    pub removing: bool,
    /// The page as it was, for a restore.
    pub page: MPage,
}

/// An act's answer made a refusal, once.
#[derive(Clone, Debug)]
pub struct Refuse {
    pub code: &'static str,
    pub message: String,
    pub committed: bool,
    pub in_ms: Option<u64>,
}

/// A reply of a walk made wrong, once.
pub type Tamper = Box<dyn FnOnce(&mut Value) + Send>;

#[derive(Default)]
pub struct MConn {
    /// Requests taken and not answered: `(id, method, params)`.
    queue: VecDeque<(u64, String, Value)>,
    /// The parked wait at the front is answered empty at its next look.
    expire: bool,
}

impl MConn {
    /// The request answered next.
    pub fn front(&self) -> Option<&(u64, String, Value)> {
        self.queue.front()
    }
}

pub struct Model {
    pub store: String,
    pub boot: String,
    pub pid: u32,
    pub profile: Option<String>,
    pub seq: u64,
    pub pages: BTreeMap<String, MPage>,
    pub gone: Vec<MGone>,
    feed: VecDeque<(u64, Value)>,
    pub kept: u64,
    pub clock: u64,
    /// The reply line's most, said in `info`.
    pub limit: usize,
    /// At most this many rows a reply (the test's way to make walks of
    /// many replies without a megabyte).
    pub per_reply: usize,
    pub pages_max: u64,
    pub conns: BTreeMap<Conn, MConn>,
    /// Every request taken: `(conn, method, params)`.
    pub log: Vec<(Conn, String, Value)>,
    /// Connections asked for, and refused (the test's).
    pub connects: u64,
    pub refuse_connect: Option<String>,
    /// The next index reply, and the next deleted rows' reply, made wrong.
    pub tamper_index: VecDeque<Tamper>,
    pub tamper_gone: VecDeque<Tamper>,
    /// Each wait answers `reset` (W5).
    pub resets: bool,
    /// The next reads of an incarnation made wrong.
    pub bad: BTreeMap<String, VecDeque<Bad>>,
    /// The next act on an incarnation refused.
    pub refuse: BTreeMap<String, VecDeque<Refuse>>,
    /// A purge whose finish fails while set: committed, not finished.
    pub purge_stuck: bool,
    minted: u64,
}

fn conv(s: &str) -> Conv {
    Conv::parse(s).unwrap()
}

impl Model {
    pub fn new() -> Model {
        Model {
            store: "st-00000000000000000000000000000001".into(),
            boot: "b-1".into(),
            pid: 4242,
            profile: None,
            seq: 0,
            pages: BTreeMap::new(),
            gone: Vec::new(),
            feed: VecDeque::new(),
            kept: 256,
            clock: WALL0,
            limit: MIB,
            per_reply: 64,
            pages_max: 64,
            conns: BTreeMap::new(),
            log: Vec::new(),
            connects: 0,
            refuse_connect: None,
            tamper_index: VecDeque::new(),
            tamper_gone: VecDeque::new(),
            resets: false,
            bad: BTreeMap::new(),
            refuse: BTreeMap::new(),
            purge_stuck: false,
            minted: 0,
        }
    }

    pub fn mint(&mut self) -> String {
        self.minted += 1;
        let mut b = [0u8; 12];
        b[4..].copy_from_slice(&self.minted.to_be_bytes());
        Inc::mint(b).to_string()
    }

    // ── changes, each counted ───────────────────────────────────────────

    fn push(&mut self, entry: Value) {
        self.seq += 1;
        self.feed.push_back((self.seq, entry));
        while self.feed.len() as u64 > self.kept {
            self.feed.pop_front();
        }
    }

    fn entry(p: &MPage) -> Value {
        json!({ "id": p.id, "inc": p.inc, "rev": p.rev })
    }

    /// A page made, at r1: its `inc`.
    pub fn make(&mut self, id: &str) -> String {
        self.make_in(id, "/home/u/Projects/x")
    }

    pub fn make_in(&mut self, id: &str, cwd: &str) -> String {
        assert!(!self.pages.contains_key(id), "{id} is there");
        let inc = self.mint();
        let p = MPage {
            id: id.into(),
            inc: Some(inc.clone()),
            rev: 1,
            state: "live",
            title: "Notes".into(),
            cwd: cwd.into(),
            chat: None,
            text: "hi".into(),
            kept: None,
            sgen: 0,
            updated_ms: self.clock,
            unread: None,
            mark: false,
        };
        self.push(Model::entry(&p));
        self.pages.insert(id.into(), p);
        inc
    }

    /// An unsupported folder whose records name no incarnation.
    pub fn unsupported(&mut self, id: &str) {
        let p = MPage {
            id: id.into(),
            inc: None,
            rev: 0,
            state: "unsupported",
            title: String::new(),
            cwd: String::new(),
            chat: None,
            text: String::new(),
            kept: None,
            sgen: 0,
            updated_ms: 0,
            unread: None,
            mark: false,
        };
        self.push(json!({ "id": id, "inc": null, "rev": null }));
        self.pages.insert(id.into(), p);
    }

    /// A row naming the incarnation another row names (a folder copied by
    /// hand, as an older lane would list it).
    pub fn twin(&mut self, id: &str, of: &str) {
        let mut p = self.pages[of].clone();
        p.id = id.into();
        self.push(Model::entry(&p));
        self.pages.insert(id.into(), p);
    }

    pub fn page(&mut self, id: &str) -> &mut MPage {
        self.pages.get_mut(id).unwrap_or_else(|| panic!("no page {id}"))
    }

    pub fn inc(&self, id: &str) -> String {
        self.pages[id].inc.clone().unwrap()
    }

    /// A change through the tool: the next `rev`, a new text.
    pub fn edit(&mut self, id: &str) {
        let clock = self.clock;
        let p = self.page(id);
        p.rev += 1;
        p.text = format!("{} r{}", p.id, p.rev);
        p.updated_ms = clock;
        let e = Model::entry(p);
        self.push(e);
    }

    /// Content changed and `rev` kept, written behind the owner (a kept
    /// value too, its `sgen` as it was): what the check finds is an entry
    /// at the same `rev`, the row equal field for field.
    pub fn touch(&mut self, id: &str, text: &str, kept: Option<&str>) {
        let p = self.page(id);
        p.text = text.into();
        if let Some(k) = kept {
            p.kept = Some(k.into());
        }
        let e = Model::entry(p);
        self.push(e);
    }

    /// The feed names a page, nothing of it changed (the end of a
    /// refusal's entry, as the check counts it).
    pub fn name(&mut self, id: &str) {
        let e = Model::entry(&self.pages[id]);
        self.push(e);
    }

    /// A folder whose row had no incarnation is gone (its id to be taken
    /// by a page with one).
    pub fn drop_folder(&mut self, id: &str) {
        let p = self.pages.remove(id).unwrap();
        assert!(p.inc.is_none());
        self.push(json!({ "id": id, "inc": null, "gone": true }));
    }

    /// The page's row as the check finds it: damaged, or live again.
    pub fn set_state(&mut self, id: &str, state: &'static str) {
        let p = self.page(id);
        p.state = state;
        let e = Model::entry(p);
        self.push(e);
    }

    /// Deleted: its row leaves and its record comes (two entries, as the
    /// lane may count it). Its `inc`.
    pub fn delete(&mut self, id: &str) -> String {
        let p = self.pages.remove(id).unwrap_or_else(|| panic!("no page {id}"));
        let inc = p.inc.clone().unwrap();
        self.push(json!({ "id": id, "inc": inc, "gone": true }));
        self.gone.push(MGone {
            id: id.into(),
            inc: inc.clone(),
            at_ms: self.clock,
            title: p.title.clone(),
            cwd: p.cwd.clone(),
            removing: false,
            page: p,
        });
        self.push(json!({ "id": id, "inc": inc, "gone": true }));
        inc
    }

    fn record(&self, inc: &str) -> Option<usize> {
        self.gone.iter().position(|g| g.inc == inc)
    }

    /// Restored: the record goes, the page is a row again at its next rev.
    pub fn restore(&mut self, inc: &str) -> Value {
        let i = self.record(inc).unwrap();
        let g = self.gone.remove(i);
        let mut p = g.page;
        p.rev += 1;
        p.updated_ms = self.clock;
        self.push(Model::entry(&p));
        let row = self.row(&p);
        self.pages.insert(p.id.clone(), p);
        row
    }

    /// Removed for good: the record goes.
    pub fn purge(&mut self, inc: &str) {
        let i = self.record(inc).unwrap();
        let g = self.gone.remove(i);
        self.push(json!({ "id": g.id, "inc": g.inc, "gone": true }));
    }

    /// A record begun being removed, with no entry yet (W14's seam).
    pub fn removing(&mut self, inc: &str) {
        let i = self.record(inc).unwrap();
        self.gone[i].removing = true;
    }

    /// The owner's check (W27 to W29): one that passes reads each marked
    /// page again and counts an entry for it; one that fails counts none.
    pub fn check(&mut self, passes: bool) {
        if !passes {
            return;
        }
        let marked: Vec<String> = self.pages.values().filter(|p| p.mark).map(|p| p.id.clone()).collect();
        for id in marked {
            let p = self.page(&id);
            p.mark = false;
            let e = Model::entry(p);
            self.push(e);
        }
    }

    /// Another owner start: a new `boot`, its feed begun again.
    pub fn restart(&mut self, boot: &str) {
        self.boot = boot.into();
        self.feed.clear();
        self.seq = 0;
        self.conns.clear();
    }

    // ── the lane's answers ───────────────────────────────────────────────

    pub fn info(&self) -> Value {
        json!({
            "service": "synaps-pages", "protocol": 1, "version": "0.1.1", "store": self.store, "boot": self.boot,
            "profile": self.profile, "daemon": { "pid": self.pid }, "host": "model",
            "catalogs": ["pages/1"], "formats": [1], "kinds": ["markdown", "stats", "status"], "sources": [], "acts": [],
            "limits": {
                "max_request_bytes": 65536, "max_response_bytes": self.limit, "changes_kept": self.kept,
                "wait_max_ms": 30000, "gone_page_max": 64, "pages_max": self.pages_max,
            },
            "methods": [],
        })
    }

    pub fn row(&self, p: &MPage) -> Value {
        let chat = p.chat.as_ref().map(|c| json!({ "bind": "cb-0000000000000001", "conv": "s1", "cwd_given": c }));
        if p.state != "live" {
            let folder = (!p.cwd.is_empty()).then(|| p.cwd.clone());
            return json!({
                "id": p.id, "inc": p.inc, "rev": null, "title": null, "sub": null, "updated_ms": null, "cwd": folder,
                "cwd_given": folder, "writer": null, "blocks": null, "sources": null, "sgen": null, "chat": null, "state": p.state,
            });
        }
        json!({
            "id": p.id, "inc": p.inc, "rev": p.rev, "title": p.title, "sub": null, "updated_ms": p.updated_ms, "cwd": p.cwd,
            "cwd_given": p.cwd, "writer": { "conv": "s1", "at_ms": p.updated_ms }, "blocks": 1, "sources": 0, "sgen": p.sgen,
            "chat": chat, "state": p.state,
        })
    }

    fn gone_row(g: &MGone) -> Value {
        json!({
            "id": g.id, "inc": g.inc, "by": "user", "hold": false, "at_ms": g.at_ms, "until_ms": g.at_ms + 30 * 86_400_000,
            "title": g.title, "cwd": g.cwd,
        })
    }

    /// Whole rows, up to the line's limit and `per_reply`, at least one.
    fn fill(&self, rows: Vec<Value>, head: &Value, max: usize) -> Vec<Value> {
        let mut probe = head.clone();
        probe["next"] = json!("x".repeat(80));
        let mut total = json!({ "id": u64::MAX, "result": probe }).to_string().len() + 1;
        let mut out = Vec::new();
        for r in rows.into_iter().take(max.min(self.per_reply)) {
            let n = r.to_string().len() + usize::from(!out.is_empty());
            if !out.is_empty() && total + n > self.limit {
                break;
            }
            total += n;
            out.push(r);
        }
        out
    }

    fn index(&mut self, p: &Value) -> Result<Value, Refuse> {
        let after = p.get("after").and_then(Value::as_str).map(str::to_string);
        let rows: Vec<Value> =
            self.pages.values().filter(|p| after.as_ref().is_none_or(|a| p.id.as_bytes() > a.as_bytes())).map(|p| self.row(p)).collect();
        let left = rows.len();
        let mut v = json!({ "store": self.store, "boot": self.boot, "seq": self.seq, "pages": [], "gone_n": self.gone.len() });
        let pages = self.fill(rows, &v, 64);
        if pages.len() < left {
            v["next"] = pages.last().unwrap()["id"].clone();
        }
        v["pages"] = Value::Array(pages);
        if let Some(t) = self.tamper_index.pop_front() {
            t(&mut v);
        }
        Model::tampered(v)
    }

    fn deleted(&mut self, p: &Value) -> Result<Value, Refuse> {
        let limit = p["limit"].as_u64().unwrap() as usize;
        assert!((1..=64).contains(&limit), "limit {limit}");
        let below = p.get("after").and_then(Value::as_str).map(|a| {
            let (ms, inc) = a.split_once('.').unwrap();
            (ms.parse::<u64>().unwrap(), inc.to_string())
        });
        let mut recs: Vec<&MGone> = self.gone.iter().filter(|g| !g.removing).collect();
        recs.sort_by(|a, b| (b.at_ms, &b.inc).cmp(&(a.at_ms, &a.inc)));
        let rows: Vec<Value> = recs
            .into_iter()
            .filter(|g| below.as_ref().is_none_or(|(ms, inc)| (g.at_ms, g.inc.as_str()) < (*ms, inc.as_str())))
            .map(Model::gone_row)
            .collect();
        let left = rows.len();
        let mut v = json!({ "gone": [] });
        let gone = self.fill(rows, &v, limit);
        if gone.len() < left {
            let last = gone.last().unwrap();
            v["next"] = json!(format!("{}.{}", last["at_ms"], last["inc"].as_str().unwrap()));
        }
        v["gone"] = Value::Array(gone);
        if let Some(t) = self.tamper_gone.pop_front() {
            t(&mut v);
        }
        Model::tampered(v)
    }

    /// A reply a tamper made an error (`{"__error": {code, message}}`).
    fn tampered(v: Value) -> Result<Value, Refuse> {
        match v.get("__error") {
            Some(e) => Err(Refuse {
                code: if e["code"] == "too_large" { "too_large" } else { "internal" },
                message: e["message"].as_str().unwrap_or("").into(),
                committed: false,
                in_ms: None,
            }),
            None => Ok(v),
        }
    }

    /// A wait's answer now, if it has one (`force`: its timeout, or a
    /// request behind it).
    fn waited(&self, p: &Value, force: bool) -> Option<Value> {
        let boot = p["since"]["boot"].as_str().unwrap();
        let since = p["since"]["seq"].as_u64().unwrap();
        let head = |reset: bool, pages: Vec<Value>| {
            let mut v = json!({ "boot": self.boot, "seq": self.seq, "pages": pages, "saved": [], "health": [] });
            if reset {
                v["reset"] = json!(true);
            }
            v
        };
        if self.resets || boot != self.boot || since > self.seq || self.seq - since > self.kept {
            return Some(head(true, Vec::new()));
        }
        let entries: Vec<Value> = self.feed.iter().filter(|(s, _)| *s > since).map(|(_, e)| e.clone()).collect();
        if entries.is_empty() {
            let t = p["timeout_ms"].as_u64().unwrap();
            return (force || t == 0).then(|| head(false, Vec::new()));
        }
        Some(head(false, entries))
    }

    fn get(&mut self, p: &Value) -> Result<Value, Refuse> {
        let inc = p["inc"].as_str().unwrap().to_string();
        let refuse = |code: &'static str, message: &str| Refuse { code, message: message.into(), committed: false, in_ms: None };
        let bad = self.bad.get_mut(&inc).and_then(VecDeque::pop_front);
        let Some(page) = self.pages.values_mut().find(|p| p.inc.as_deref() == Some(inc.as_str())) else {
            return Err(refuse("not_found", &format!("no live page is {inc}")));
        };
        match page.state {
            "damaged" => return Err(refuse("unavailable", &format!("page {} is damaged", page.id))),
            "unsupported" => return Err(refuse("unsupported", "a newer cards")),
            _ => {}
        }
        if let Some(u) = page.unread {
            page.mark = true;
            return Err(refuse(
                "unavailable",
                match u {
                    Unread::Mismatch => "its files aren't the page they were when last checked",
                    Unread::Io => "a record couldn't be read (Input/output error)",
                },
            ));
        }
        let mut page = page.clone();
        match &bad {
            Some(Bad::Unavailable) => return Err(refuse("unavailable", "damaged")),
            Some(Bad::Stored) => return Err(refuse("unavailable", "the change is stored, and not read back yet")),
            Some(Bad::Rev(r)) => page.rev = *r,
            _ => {}
        }
        let mut v = records(&page, self.clock);
        let other = self.mint();
        match bad {
            Some(Bad::Ident) => v["ident"]["inc"] = json!(other),
            Some(Bad::Page) => {
                v["page"]["owner"]["cwd"] = json!("/elsewhere");
            }
            Some(Bad::PageId) => v["page"]["id"] = json!("elsewhere"),
            Some(Bad::PageInc) => v["page"]["inc"] = json!(other),
            Some(Bad::Saved) => {
                if v["saved"].is_null() {
                    v["saved"] = json!({ "format": 1, "inc": other, "sgen": 1, "forms": {} });
                } else {
                    v["saved"]["inc"] = json!(other);
                }
            }
            _ => {}
        }
        Ok(v)
    }

    fn act(&mut self, method: &str, p: &Value) -> Result<Value, Refuse> {
        let inc = p["inc"].as_str().unwrap().to_string();
        if let Some(r) = self.refuse.get_mut(&inc).and_then(VecDeque::pop_front) {
            return Err(r);
        }
        let refuse = |code: &'static str, message: String| Refuse { code, message, committed: false, in_ms: None };
        match method {
            "pages.trash" => {
                let Some(id) = self.pages.values().find(|p| p.inc.as_deref() == Some(inc.as_str())).map(|p| p.id.clone()) else {
                    return Err(refuse("not_found", format!("no page is {inc}")));
                };
                self.delete(&id);
                let g = &self.gone[self.record(&inc).unwrap()];
                Ok(Model::gone_row(g))
            }
            "pages.restore" => match self.record(&inc) {
                Some(i) if !self.gone[i].removing => {
                    if self.pages.len() as u64 >= self.pages_max {
                        return Err(refuse("full", format!("{} pages already; delete one to restore this one", self.pages_max)));
                    }
                    Ok(self.restore(&inc))
                }
                _ => Err(refuse("not_found", format!("no deleted page is {inc}"))),
            },
            "pages.purge" => {
                if self.pages.values().any(|p| p.inc.as_deref() == Some(inc.as_str())) {
                    return Err(refuse("not_allowed", format!("{inc} is live again")));
                }
                let Some(i) = self.record(&inc) else {
                    return Err(refuse("not_found", format!("no deleted page is {inc}")));
                };
                if self.purge_stuck {
                    if !self.gone[i].removing {
                        self.gone[i].removing = true;
                        let (id, inc) = (self.gone[i].id.clone(), self.gone[i].inc.clone());
                        self.push(json!({ "id": id, "inc": inc, "gone": true }));
                    }
                    return Err(Refuse {
                        code: "unavailable",
                        message: format!("removing {inc} for good isn't finished (its files)"),
                        committed: true,
                        in_ms: None,
                    });
                }
                if self.gone[i].removing {
                    let g = self.gone.remove(i);
                    self.push(json!({ "id": g.id, "inc": g.inc, "gone": true }));
                } else {
                    self.purge(&inc);
                }
                Ok(json!({ "removed": true }))
            }
            _ => unreachable!(),
        }
    }

    // ── connections ─────────────────────────────────────────────────────

    /// Connection `conn`: its `info`, or the test's refusal.
    pub fn connect(&mut self, conn: Conn) -> Result<Value, String> {
        self.connects += 1;
        if let Some(why) = self.refuse_connect.clone() {
            return Err(why);
        }
        self.conns.insert(conn, MConn::default());
        Ok(self.info())
    }

    pub fn close(&mut self, conn: Conn) {
        self.conns.remove(&conn);
    }

    /// A request taken (queued; answered as replies are delivered).
    pub fn take(&mut self, conn: Conn, id: u64, method: &str, params: Value) {
        self.log.push((conn, method.into(), params.clone()));
        self.conns.entry(conn).or_default().queue.push_back((id, method.into(), params));
    }

    /// The parked wait on `conn` answers empty at its next look.
    pub fn time_out(&mut self, conn: Conn) {
        if let Some(c) = self.conns.get_mut(&conn) {
            c.expire = true;
        }
    }

    /// Whether `conn` has a reply to give now (a parked wait alone hasn't).
    pub fn ready(&self, conn: Conn) -> bool {
        let Some(c) = self.conns.get(&conn) else { return false };
        match c.queue.front() {
            None => false,
            Some((_, m, p)) if m == "pages.wait" => c.queue.len() > 1 || c.expire || self.waited(p, false).is_some(),
            Some(_) => true,
        }
    }

    /// The next reply line on `conn`, answered now; none while only a
    /// parked wait is there.
    pub fn answer(&mut self, conn: Conn) -> Option<String> {
        if !self.ready(conn) {
            return None;
        }
        let c = self.conns.get_mut(&conn)?;
        let (id, method, params) = c.queue.pop_front()?;
        let force = !c.queue.is_empty() || std::mem::take(&mut c.expire);
        let r = match method.as_str() {
            "pages.wait" => Ok(self.waited(&params, force).expect("ready")),
            "pages.index" => self.index(&params),
            "pages.gone" => self.deleted(&params),
            "pages.get" => self.get(&params),
            "pages.trash" | "pages.restore" | "pages.purge" => self.act(&method, &params),
            other => Err(Refuse { code: "unknown_method", message: other.into(), committed: false, in_ms: None }),
        };
        let mut line = match r {
            Ok(v) => json!({ "id": id, "result": v }),
            Err(e) => {
                let mut err = json!({ "code": e.code, "message": e.message });
                if let Some(ms) = e.in_ms {
                    err["in_ms"] = json!(ms);
                }
                if e.committed {
                    err["committed"] = json!(true);
                }
                json!({ "id": id, "error": err })
            }
        }
        .to_string();
        line.push('\n');
        Some(line)
    }

    /// The requests taken on `conn`, by method, in order.
    pub fn sent(&self, conn: Conn) -> Vec<&str> {
        self.log.iter().filter(|(c, _, _)| *c == conn).map(|(_, m, _)| m.as_str()).collect()
    }

    pub fn count(&self, method: &str) -> usize {
        self.log.iter().filter(|(_, m, _)| m == method).count()
    }
}

/// A page's three records, as cards writes them (`cards_spec::page`).
pub fn records(p: &MPage, now: u64) -> Value {
    let id = PageId::parse(&p.id).unwrap();
    let inc = Inc::parse(p.inc.as_deref().unwrap()).unwrap();
    let owner = Owner { conv: conv("s1"), cwd: p.cwd.clone(), cwd_given: p.cwd.clone() };
    let input = json!({
        "page": p.id, "title": p.title, "ops": [{ "op": "put", "id": "m", "kind": "markdown", "body": { "text": p.text } }],
    });
    let call = parse_call(&input, &Offer::ALL).unwrap();
    let digest = call.digest();
    let Call::Change(change) = call else { panic!("a change") };
    let actor = Actor { conv: conv("s1"), cwd_given: p.cwd.clone(), at_ms: now, random: [7; 8] };
    let mut page = Page::create(id.clone(), inc, owner.clone(), &change, digest, &actor).unwrap();
    page.rev = u32::try_from(p.rev).unwrap();
    let ident =
        Ident { id, inc, created_ms: WALL0, owner, created: Created::Kept { digest, conv: conv("s1"), at_ms: WALL0 }, recovered: false };
    let saved = p.kept.as_ref().map(|k| Saved {
        inc,
        sgen: p.sgen,
        forms: BTreeMap::from([(
            "f".to_string(),
            Kept {
                schema: Digest::parse("0123456789abcdef").unwrap(),
                n: 1,
                values: BTreeMap::from([("v".to_string(), json!(k))]),
                at_ms: now,
            },
        )]),
    });
    json!({ "ident": ident, "page": page, "saved": saved })
}
