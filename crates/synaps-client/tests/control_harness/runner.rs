//! A family's binary (`harness = false`), as E1's is: listed, skipped or
//! run as libtest and nextest ask.

use std::path::{Path, PathBuf};
use std::process::Command;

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
/// as `<binary> daemon`.
/// `family` is `None` where the lane isn't built (Windows, before D6).
pub(crate) fn main(bin: &str, name: &str, family: Option<Family>) {
    if std::env::args().nth(1).as_deref() == Some("daemon") {
        run(bin, name, family, true);
        return;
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
        let me = std::env::current_exe().unwrap();
        let status = Command::new(me).arg("daemon").status().unwrap();
        std::process::exit(status.code().unwrap_or(1));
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
