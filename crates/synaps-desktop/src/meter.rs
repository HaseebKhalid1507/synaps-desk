//! The context meter (context-meter `NOTES.md`, Take 3, Grid, Haseeb
//! 12-04): a hundred square cells, twenty columns of five, each 1 % of
//! the model's window, filled bottom to top then left to right, lit in its
//! part's colour (the breakdown is the meter).
//!
//! **Honesty.** How many cells are lit is the measured number
//! (`Stats::context`, the last model call's prompt as its own `Usage`
//! said it: `clamp(round(ratio × 100), 1, 100)` over 0); whose they are is
//! the estimate (`contents::breakdown`, dealt by largest remainder in
//! [`Part`]'s order, so the lit count never changes with the split). **A
//! lit cell is measured; an outlined cell is an estimate**: after a
//! compaction (the context not measured) the history's estimate is
//! outlined cells, and an ink outline marks the cell the level reached
//! before it, until a call measures the context again. 75 % ([`HOT`]) is
//! the one marker: the red rail under the last five columns. No window
//! size: no cell lit, no numerals.
//!
//! **Two levels** (Haseeb 12-04, 03:40, as the dial's): full for the whole
//! turn, tool runs and pauses included; the turn done, the lit colours one
//! step down (`mix(ground, c, 0.6)`), no soft tile. They step with the
//! section's draw; nothing fades. A lit colour under 1.6:1 against an
//! unlit cell is stepped toward ink a tenth at a time until it is over.
//!
//! **Motion** (decoration, never a level the context did not have): a
//! call's end prints the new cells in order, each from ink to its colour;
//! crossing 75 % flashes the rail once; a compaction drains the grid from
//! the top down, last column first, then prints the estimate's outlines.
//! The section's frame holds what stays put; the beat layer paints only
//! what moves, for at most [`Move::dur`] (under 1.4 s) after the context
//! changed: it never wakes while a call streams with no change, at rest or
//! between turns. Reduced motion / Off: no layer, the section draws it all.
//! Quads and sprites only (the soft tile is the dial's [`GLOW`] tile,
//! tinted), never a path; square, no radius.

#[cfg(test)]
#[path = "meter_tests.rs"]
mod tests;
