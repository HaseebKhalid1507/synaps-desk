//! Retained tool output (synaps-desk `retained-output.md`, O1a): the
//! receipts that make each call's result consumed once, with their two
//! fences, and the output ledger that admits a retained copy before it's
//! made. Both are I/O-free: the desk's window ledger (`wirefiles.rs`)
//! embeds the ledger and its folds drive the receipts (O1b).
//!
//! The constants, in the house style of the desktop's `images.rs`: each
//! says what it bounds, and the ones measured say where.

pub mod ledger;
pub mod receipts;
pub mod text;

use crate::transcript::ToolOutcome;

/// Every retained output's bytes and entry costs in a window, inside the
/// window ledger's `FILE_SOURCE_BYTES`: pinned, orphaned and borrowed
/// outputs included. A ceiling for outputs, not a reservation for files.
/// Measured: `ledger::tests::the_ceiling_holds_31_finals_and_the_default_269`.
pub const OUTPUT_BYTES: usize = 8 << 20;
/// One output's kept bytes: past it, the desk cut ([`ledger::desk_cut`]).
pub const OUTPUT_PAYLOAD_MAX: usize = 1 << 20;
/// Entries (retained outputs) per lineage.
pub const OUTPUTS_MAX: usize = 256;
/// Metadata charged per retained version, inside [`OUTPUT_BYTES`]: its
/// label, its id, its parsed record's fixed fields and its share of the
/// ledger's containers. Measured: `ledger::tests::entry_cost_covers_the_layout`.
pub const ENTRY_COST: usize = 1 << 10;
/// An entry's label, cut at a char boundary.
pub const LABEL_MAX: usize = 256;
/// The longest `tool_use_id` eligible for capture.
pub const CALL_ID_MAX: usize = 128;
/// Receipts per lineage (or worker view).
pub const RECEIPTS_MAX: usize = 1024;
/// Receipts per window: a count. Their memory, containers included, is at
/// most [`RECEIPT_BYTES_MAX`] plus [`receipts::INDEX_FLOOR_BYTES`] per index.
pub const RECEIPTS_WINDOW_MAX: usize = 8192;
/// What [`RECEIPTS_WINDOW_MAX`] receipts can hold in their containers:
/// each lineage's capacity is at most twice its count (or its floor), so
/// `2 × 8,192 × 64 B` = 1 MiB. Measured:
/// `receipts::tests::receipts_memory_stays_inside_its_bound`.
pub const RECEIPT_BYTES_MAX: usize = 2 * RECEIPTS_WINDOW_MAX * std::mem::size_of::<receipts::Receipt>();
/// Eligible History results a first fold considers, newest first. It
/// bounds attempts, not what's retained, and not the ring's Live lane.
pub const ATTACH_ELIGIBLE: usize = 64;

/// How a retained result's call ended, as its text says
/// (`retained-output.md` §3): its [`ToolOutcome`], read from the text's two
/// ends ([`text::ResultText::ends`]), and for a cancel whether its words
/// came alone, no output of the call's before them. Kept on the entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub of: ToolOutcome,
    pub alone: bool,
}

impl Outcome {
    /// No marker recognized ([`ToolOutcome::Ok`]): the default, not a
    /// verified success.
    pub const OK: Outcome = Outcome { of: ToolOutcome::Ok, alone: false };
}
