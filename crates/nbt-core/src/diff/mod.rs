//! Narrative Red/Green Section Diff & Management Promise Audit engine (owned by Worker 2: narrative-diff).

pub mod promise_audit;
pub mod section_diff;

pub use promise_audit::{
    build_dual_year_metric_snapshots, compute_metric_snapshots_from_list, delete_promise_audit,
    list_promise_audits, run_promise_audit_for_db_path, run_promise_audit_on_conn,
    save_promise_audits_replacing_pair,
};
pub use section_diff::{
    bigram_dice_similarity, compute_inline_diff_tokens, compute_report_section_diff,
    normalize_section_title,
};
