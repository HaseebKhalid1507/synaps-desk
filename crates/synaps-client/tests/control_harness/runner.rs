//! A family's binary (`harness = false`), as E1's is: listed, skipped or
//! run as libtest and nextest ask.

use std::path::{Path, PathBuf};

/// A family: given `cards-ext` and `synaps-desk`, its cases' lines.
pub(crate) type Family = fn(&Path, &Path) -> Vec<String>;

/// libtest's arguments as nextest and `cargo test` give them (as E1 reads
/// them): the filters, `--list`, `--ignored` and `--exact`.
struct Args {
    filters: Vec<String>,
    list: bool,
    ignored: bool,
    exact: bool,
}

fn args() -> Args {
    let mut a = Args { filters: Vec::new(), list: false, ignored: false, exact: false };
    let mut it = std::env::args().skip(1);
    while let Some(x) = it.next() {
        match x.as_str() {
            "--list" => a.list = true,
            "--ignored" => a.ignored = true,
            "--exact" => a.exact = true,
            "--format" | "--test-threads" | "--skip" | "--color" | "--logfile" | "--shuffle-seed" | "-Z" => {
                it.next();
            }
            o if o.starts_with('-') => {}
            f => a.filters.push(f.to_string()),
        }
    }
    a
}

/// A family's binary: one test, `name`, listed as a test when
/// `DESK_PINNED_CARDS_BIN` names a folder and `#[ignore]`d when it
/// doesn't, so CI reports it skipped and never counts it passed. Run by
/// its name without the binaries, it fails. `cards-ext`'s parent must be a
/// daemon by its argv (as for E1): the family runs in this binary again,
/// as `<binary> daemon`, under a supervisor that ends its whole process
/// tree ([`super::tree::supervise`]); `<binary> hang` is the stuck tree the
/// supervisor's self-test ends.
/// `family` is `None` where the lane isn't built (Windows, before D6).
pub(crate) fn main(bin: &str, name: &str, family: Option<Family>) {
    match std::env::args().nth(1).as_deref() {
        Some("daemon") => {
            run(bin, name, family, true);
            return;
        }
        #[cfg(unix)]
        Some("hang") => super::tree::hang(),
        _ => {}
    }
    let a = args();
    let pinned = family.is_some() && std::env::var_os("DESK_PINNED_CARDS_BIN").is_some_and(|v| !v.is_empty());
    let named = |f: &String| if a.exact { f == name } else { name.contains(f.as_str()) };
    let selected = a.filters.is_empty() || a.filters.iter().any(named);
    if a.list {
        if selected && a.ignored != pinned {
            println!("{name}: test");
        }
        return;
    }
    if !selected {
        println!("{bin}: 0 passed, 0 skipped, 0 failed ({name} filtered out)");
        return;
    }
    run(bin, name, family, !a.filters.is_empty());
}

/// `asked`: run by its name (nextest's `--exact <name>`), where a skip
/// would read as a pass: without its binaries, that fails.
fn run(bin: &str, name: &str, family: Option<Family>, asked: bool) {
    let Some(family) = family else {
        if asked {
            println!("case {name} ... FAILED (run by name, and the lane needs a Unix)");
            std::process::exit(1);
        }
        println!("{bin}: the lane needs a Unix; nothing to run");
        return;
    };
    let Some(dir) = std::env::var_os("DESK_PINNED_CARDS_BIN").filter(|v| !v.is_empty()).map(PathBuf::from) else {
        if asked {
            println!("case {name} ... FAILED (run by name, and DESK_PINNED_CARDS_BIN names no folder)");
            println!("{bin}: 0 passed, 0 skipped, 1 failed");
            std::process::exit(1);
        }
        println!("case {name} ... skipped (DESK_PINNED_CARDS_BIN names no folder with cards-ext and synaps-desk)");
        println!("{bin}: 0 passed, 1 skipped, 0 failed");
        return;
    };
    let (ext, cli) = (dir.join("cards-ext"), dir.join("synaps-desk"));
    assert!(ext.is_file() && cli.is_file(), "DESK_PINNED_CARDS_BIN: {} lacks cards-ext or synaps-desk", dir.display());
    if std::env::args().nth(1).as_deref() != Some("daemon") {
        #[cfg(unix)]
        supervised(bin, name);
    }
    match std::panic::catch_unwind(|| family(&ext, &cli)) {
        Ok(_) => {
            println!("case {name} ... ok");
            println!("{bin}: 1 passed, 0 skipped, 0 failed");
        }
        Err(_) => {
            println!("case {name} ... FAILED");
            println!("{bin}: 0 passed, 0 skipped, 1 failed");
            std::process::exit(1);
        }
    }
}

/// The family as `<binary> daemon`, its tree supervised: within
/// [`super::tree::FAMILY_S`], and nothing it started left after it,
/// whether it ends on time or not. The supervisor's self-test first.
#[cfg(unix)]
fn supervised(bin: &str, name: &str) -> ! {
    use super::tree::{FAMILY_S, panics, supervise, supervisor_reaps_the_tree};
    use std::process::{Command, Stdio};
    use std::time::Duration;
    if let Some(why) = panics(supervisor_reaps_the_tree) {
        failed(bin, name, &format!("supervisor_reaps_the_tree: {why}"));
    }
    println!("case supervisor_reaps_the_tree ... ok");
    let me = std::env::current_exe().unwrap();
    let within = Duration::from_secs(FAMILY_S);
    let s = supervise(Command::new(me).arg("daemon").stdin(Stdio::null()), within, |_| {});
    if !s.empty {
        failed(bin, name, &format!("its process group isn't empty {within:?} on"));
    }
    match s.status {
        None => failed(bin, name, &format!("no end within {within:?}: its tree killed and reaped, {} besides its root", s.swept)),
        Some(_) if s.swept > 0 => failed(bin, name, &format!("it left {} processes behind (killed and reaped)", s.swept)),
        Some(status) => std::process::exit(status.code().unwrap_or(1)),
    }
}

#[cfg(unix)]
fn failed(bin: &str, name: &str, why: &str) -> ! {
    println!("case {name} ... FAILED ({why})");
    println!("{bin}: 0 passed, 0 skipped, 1 failed");
    std::process::exit(1)
}
