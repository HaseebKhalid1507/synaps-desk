//! A broker on a loopback socket for tests (std threads): it records each
//! request (its method, target and `Authorization` header) and answers with
//! what the test's function says. [`avante`] serves the provider list and
//! the snapshots captured from a real broker (scrubbed).

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

/// A request as the fake read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub target: String,
    pub authorization: Option<String>,
}

/// How the fake answers.
pub enum Reply {
    /// A status and a JSON body, with its `Content-Length`.
    Json(u16, String),
    /// These bytes, as they are, then the close.
    Raw(Vec<u8>),
    /// Nothing, for this long, then the close.
    Hang(Duration),
    /// These bytes, then nothing for this long, then the close.
    RawThenHang(Vec<u8>, Duration),
}

/// The status line's words for `code`.
fn reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        301 => "Moved Permanently",
        302 => "Found",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Other",
    }
}

impl Reply {
    /// `{"error": words}` with `code`.
    pub fn error(code: u16, words: &str) -> Reply {
        Reply::Json(code, serde_json::json!({ "error": words }).to_string())
    }

    /// A 3xx to `location`.
    pub fn redirect(code: u16, location: &str) -> Reply {
        Reply::Raw(
            format!("HTTP/1.1 {code} {}\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", reason(code))
                .into_bytes(),
        )
    }

    fn send(self, stream: &mut TcpStream) {
        let hold = match &self {
            Reply::RawThenHang(_, d) => Some(*d),
            _ => None,
        };
        if let Some(bytes) = self.bytes() {
            let _ = stream.write_all(&bytes);
            let _ = stream.flush();
        }
        if let Some(d) = hold {
            std::thread::sleep(d);
        }
    }

    fn bytes(self) -> Option<Vec<u8>> {
        match self {
            Reply::Json(code, body) => Some(
                format!(
                    "HTTP/1.1 {code} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    reason(code),
                    body.len()
                )
                .into_bytes(),
            ),
            Reply::Raw(b) | Reply::RawThenHang(b, _) => Some(b),
            Reply::Hang(d) => {
                std::thread::sleep(d);
                None
            }
        }
    }
}

type Answer = dyn Fn(&Request) -> Reply + Send + Sync;

/// An answer, boxed (a test's list of them).
pub type Boxed = Box<Answer>;

/// The fake broker: listening until the test ends.
pub struct FakeBroker {
    pub addr: SocketAddr,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl FakeBroker {
    pub fn start(answer: impl Fn(&Request) -> Reply + Send + Sync + 'static) -> FakeBroker {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let answer: Arc<Answer> = Arc::new(answer);
        let seen = requests.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let (answer, seen) = (answer.clone(), seen.clone());
                std::thread::spawn(move || serve(stream, &*answer, &seen));
            }
        });
        FakeBroker { addr, requests }
    }

    /// `http://127.0.0.1:<port>`.
    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// The requests read so far.
    pub fn requests(&self) -> Vec<Request> {
        self.requests.lock().unwrap().clone()
    }
}

fn serve(mut stream: TcpStream, answer: &Answer, seen: &Mutex<Vec<Request>>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let head = String::from_utf8_lossy(&buf).to_string();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let (method, target) = (first.next().unwrap_or_default().to_string(), first.next().unwrap_or_default().to_string());
    let authorization = lines
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("authorization"))
        .map(|(_, v)| v.trim().to_string());
    let request = Request { method, target, authorization };
    seen.lock().unwrap().push(request.clone());
    answer(&request).send(&mut stream);
}

/// The provider list captured from avante's broker (26 providers; its
/// accounts' identities, id prefixes and fingerprints scrubbed).
pub const CAPABILITIES: &str = include_str!("../../tests/fixtures/broker_capabilities_avante.json");

/// The snapshots captured from avante's broker, by `provider/account`
/// (`inference2` is `work`, as in `auth_state_avante.json`; identity
/// fields scrubbed; times moved to a minute before that report).
pub const SNAPSHOTS: &str = include_str!("../../tests/fixtures/broker_snapshots_avante.json");

/// [`SNAPSHOTS`], decoded.
pub fn snapshots() -> Value {
    serde_json::from_str(SNAPSHOTS).unwrap()
}

/// The `provider` and `account` of a `/usage/snapshot` target.
pub fn snapshot_of(target: &str) -> Option<(String, String)> {
    let query = target.strip_prefix("/usage/snapshot?")?;
    let mut provider = None;
    let mut account = None;
    for pair in query.split('&') {
        match pair.split_once('=')? {
            ("provider", v) => provider = Some(v.to_string()),
            ("account", v) => account = Some(v.to_string()),
            _ => {}
        }
    }
    Some((provider?, account?))
}

/// avante's broker as captured, behind `token`: the provider list, and a
/// snapshot per account of `snapshots` (`provider/account` keys); another
/// account is a 404, a wrong or missing token a 401, as the real one's.
pub fn avante(token: &str, snapshots: Value) -> impl Fn(&Request) -> Reply + Send + Sync + 'static {
    let expected = format!("Bearer {token}");
    move |r: &Request| {
        if r.authorization.as_deref() != Some(expected.as_str()) {
            return Reply::error(401, "bad machine auth");
        }
        if r.method != "GET" {
            return Reply::error(405, "method not allowed");
        }
        if r.target == "/capabilities" {
            return Reply::Json(200, CAPABILITIES.to_string());
        }
        match snapshot_of(&r.target) {
            Some((p, a)) => match snapshots.get(format!("{p}/{a}")) {
                Some(s) => Reply::Json(200, s.to_string()),
                None => Reply::error(404, &format!("unknown account '{a}' for provider '{p}'")),
            },
            None => Reply::error(404, "not found"),
        }
    }
}
