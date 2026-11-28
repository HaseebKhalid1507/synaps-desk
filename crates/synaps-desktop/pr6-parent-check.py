#!/usr/bin/env python3
"""PR 6 parent red (Shady #118 B5): build the parent suite from the head's
tests (`build HEAD_FILE ADAPTERS OUT`), or check that each test the parent
suite holds is byte-identical to the head's (`check HEAD_FILE OUT`)."""
import re, sys

COPIED = [
    # helpers whose bodies compile on main as they are
    "split_in_file", "next_launch", "split_row", "lock_refused", "split_not_saved",
    "meters", "delta", "shell", "idle_for", "settings_idle", "pane_ignores_a_stream",
    # the tests
    "split_off_writes_json_false_and_a_relaunch_has_no_split", "split_panes_waits_for_next_launch",
    "split_saved_back_to_its_launch_value_does_not_wait", "split_off_that_fails_claims_nothing",
    "split_back_on_that_fails_still_waits", "split_an_older_save_lands_under_a_newer_choice",
    "sticky_crumb_is_the_top_category", "sticky_crumb_takes_no_wheel", "nothing_under_the_band_takes_a_click_or_hover",
    "sticky_placement_is_the_same_at_every_level_and_asks_no_frame",
    "a_reference_value_past_256_bytes_shows_its_start_and_length", "settings_has_no_tracked_caps",
    "window_paints_see_a_beat_only_frame", "window_paints_see_a_cached_app_frame",
    "settings_idle_full", "settings_idle_reduced", "settings_idle_off",
    "settings_pane_ignores_a_stream", "settings_pane_ignores_a_stream_reduced", "settings_pane_ignores_a_stream_off",
    "keys_reach_the_app_from_the_pane", "the_wheel_reaches_what_the_window_does_not_show",
]

def items(src):
    """Each top-level fn: name -> its text (docs and attributes with it)."""
    lines = src.split("\n")
    out = {}
    for i, l in enumerate(lines):
        m = re.match(r"(pub\(super\) )?fn ([a-z0-9_]+)\(", l)
        if not m:
            continue
        s = i
        while s > 0 and (lines[s - 1].startswith("///") or lines[s - 1].startswith("#[")):
            s -= 1
        e = i
        while lines[e] != "}":
            e += 1
        out[m.group(2)] = "\n".join(lines[s:e + 1])
    return out

def main():
    mode, head = sys.argv[1], open(sys.argv[2]).read()
    h = items(head)
    if mode == "build":
        adapters, out = open(sys.argv[3]).read(), sys.argv[4]
        body = "\n\n".join(h[n] for n in COPIED)
        open(out, "w").write(adapters + "// ── copied from the PR head's settings_rows_ui_tests.rs, byte for byte ──\n\n" + body + "\n")
        print(f"built {out}: {len(COPIED)} items")
    else:
        p = items(open(sys.argv[3]).read())
        bad = [n for n in COPIED if p.get(n) != h.get(n)]
        tests = [n for n in COPIED if h[n].count("#[gpui_kit::test]") or h[n].count("#[test]")]
        print(f"{len(COPIED) - len(bad)} of {len(COPIED)} identical ({len(tests)} tests); differing: {bad}")
        sys.exit(1 if bad else 0)

main()
