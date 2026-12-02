//! Pre-aggregated hourly and daily analytics rollup value objects (no I/O).

use serde::{Deserialize, Serialize};

/// One hourly analytics bucket aggregated per `(bucket_start_ms, dcc_type, tool_name)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HourlyRollupRow {
    pub bucket_start_ms: i64,
    pub dcc_type: String,
    pub tool_name: String,
    pub calls_total: u64,
    pub calls_success: u64,
    pub calls_failed: u64,
    pub duration_ms_sum: u64,
    pub duration_ms_min: u64,
    pub duration_ms_max: u64,
    pub tokens_input: u64,
    pub tokens_output: u64,
    pub tokens_response_original: u64,
    pub tokens_response_returned: u64,
    pub tokens_saved: u64,
    pub llm_prompt_tokens: u64,
    pub llm_completion_tokens: u64,
    pub llm_total_tokens: u64,
}

/// One daily analytics bucket aggregated per `(bucket_date, dcc_type)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyRollupRow {
    pub bucket_date: String,
    pub dcc_type: String,
    pub calls_total: u64,
    pub calls_success: u64,
    pub calls_failed: u64,
    pub duration_ms_sum: u64,
    pub duration_ms_min: u64,
    pub duration_ms_max: u64,
    pub tokens_input: u64,
    pub tokens_output: u64,
    pub tokens_response_original: u64,
    pub tokens_response_returned: u64,
    pub tokens_saved: u64,
    pub llm_prompt_tokens: u64,
    pub llm_completion_tokens: u64,
    pub llm_total_tokens: u64,
}
