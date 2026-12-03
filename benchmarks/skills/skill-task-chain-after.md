## Task-chain evidence

12 fixture runs, schema 1, verdict **PASS**.

| group | success | false reject | wrong route | calls/task | recovery/task | valid output | context tokens | cold p50 ms | first tool p50 ms |
|---|---|---|---|---|---|---|---|---|---|
| dcc_filtered/borrowed_builtin | 1.000 | 0.000 | 0.000 | 8.000 | 0.000 | 1.000 | 101.000 | 0.559 | 1.185 |
| dcc_filtered/clean | 1.000 | 0.000 | 0.000 | 6.000 | 0.000 | 1.000 | 113.000 | 0.183 | 0.470 |
| dcc_filtered/hard_negative | 1.000 | 0.000 | 0.000 | 6.667 | 0.000 | 1.000 | 211.000 | 0.301 | 0.551 |
| unfiltered/borrowed_builtin | 1.000 | 0.000 | 0.000 | 8.000 | 0.000 | 1.000 | 101.000 | 0.133 | 0.258 |
| unfiltered/clean | 1.000 | 0.000 | 0.000 | 6.000 | 0.000 | 1.000 | 113.000 | 0.218 | 0.382 |
| unfiltered/hard_negative | 1.000 | 0.000 | 0.000 | 6.667 | 0.000 | 1.000 | 211.000 | 0.183 | 0.454 |

Gates: clean success >= 100%, wrong route <= 0%, valid output >= 100%. Retrieval hit rate is a separate gate and does not substitute for these.

### Before / after (baseline `skill-audit-pre-task-chain-v1`)

| group | metric | before | after | delta |
|---|---|---|---|---|
| dcc_filtered/borrowed_builtin | calls_per_task | not_measured | 8.000 | not_measured |
| dcc_filtered/borrowed_builtin | cold_start_p50_ms | not_measured | 0.559 | not_measured |
| dcc_filtered/borrowed_builtin | cold_start_p95_ms | not_measured | 0.559 | not_measured |
| dcc_filtered/borrowed_builtin | context_tokens | not_measured | 101.000 | not_measured |
| dcc_filtered/borrowed_builtin | false_reject_rate | not_measured | 0.000 | not_measured |
| dcc_filtered/borrowed_builtin | final_output_valid_rate | not_measured | 1.000 | not_measured |
| dcc_filtered/borrowed_builtin | first_callable_p50_ms | not_measured | 1.185 | not_measured |
| dcc_filtered/borrowed_builtin | first_callable_p95_ms | not_measured | 1.185 | not_measured |
| dcc_filtered/borrowed_builtin | recovery_calls_per_task | not_measured | 0.000 | not_measured |
| dcc_filtered/borrowed_builtin | runs | not_measured | 1.000 | not_measured |
| dcc_filtered/borrowed_builtin | task_success_rate | not_measured | 1.000 | not_measured |
| dcc_filtered/borrowed_builtin | wrong_route_rate | not_measured | 0.000 | not_measured |
| dcc_filtered/clean | calls_per_task | not_measured | 6.000 | not_measured |
| dcc_filtered/clean | cold_start_p50_ms | not_measured | 0.183 | not_measured |
| dcc_filtered/clean | cold_start_p95_ms | not_measured | 0.496 | not_measured |
| dcc_filtered/clean | context_tokens | not_measured | 113.000 | not_measured |
| dcc_filtered/clean | false_reject_rate | not_measured | 0.000 | not_measured |
| dcc_filtered/clean | final_output_valid_rate | not_measured | 1.000 | not_measured |
| dcc_filtered/clean | first_callable_p50_ms | not_measured | 0.470 | not_measured |
| dcc_filtered/clean | first_callable_p95_ms | not_measured | 3.063 | not_measured |
| dcc_filtered/clean | recovery_calls_per_task | not_measured | 0.000 | not_measured |
| dcc_filtered/clean | runs | not_measured | 2.000 | not_measured |
| dcc_filtered/clean | task_success_rate | not_measured | 1.000 | not_measured |
| dcc_filtered/clean | wrong_route_rate | not_measured | 0.000 | not_measured |
| dcc_filtered/hard_negative | calls_per_task | not_measured | 6.667 | not_measured |
| dcc_filtered/hard_negative | cold_start_p50_ms | not_measured | 0.301 | not_measured |
| dcc_filtered/hard_negative | cold_start_p95_ms | not_measured | 1.349 | not_measured |
| dcc_filtered/hard_negative | context_tokens | not_measured | 211.000 | not_measured |
| dcc_filtered/hard_negative | false_reject_rate | not_measured | 0.000 | not_measured |
| dcc_filtered/hard_negative | final_output_valid_rate | not_measured | 1.000 | not_measured |
| dcc_filtered/hard_negative | first_callable_p50_ms | not_measured | 0.551 | not_measured |
| dcc_filtered/hard_negative | first_callable_p95_ms | not_measured | 1.506 | not_measured |
| dcc_filtered/hard_negative | recovery_calls_per_task | not_measured | 0.000 | not_measured |
| dcc_filtered/hard_negative | runs | not_measured | 3.000 | not_measured |
| dcc_filtered/hard_negative | task_success_rate | not_measured | 1.000 | not_measured |
| dcc_filtered/hard_negative | wrong_route_rate | not_measured | 0.000 | not_measured |
| unfiltered/borrowed_builtin | calls_per_task | not_measured | 8.000 | not_measured |
| unfiltered/borrowed_builtin | cold_start_p50_ms | not_measured | 0.133 | not_measured |
| unfiltered/borrowed_builtin | cold_start_p95_ms | not_measured | 0.133 | not_measured |
| unfiltered/borrowed_builtin | context_tokens | not_measured | 101.000 | not_measured |
| unfiltered/borrowed_builtin | false_reject_rate | not_measured | 0.000 | not_measured |
| unfiltered/borrowed_builtin | final_output_valid_rate | not_measured | 1.000 | not_measured |
| unfiltered/borrowed_builtin | first_callable_p50_ms | not_measured | 0.258 | not_measured |
| unfiltered/borrowed_builtin | first_callable_p95_ms | not_measured | 0.258 | not_measured |
| unfiltered/borrowed_builtin | recovery_calls_per_task | not_measured | 0.000 | not_measured |
| unfiltered/borrowed_builtin | runs | not_measured | 1.000 | not_measured |
| unfiltered/borrowed_builtin | task_success_rate | not_measured | 1.000 | not_measured |
| unfiltered/borrowed_builtin | wrong_route_rate | not_measured | 0.000 | not_measured |
| unfiltered/clean | calls_per_task | not_measured | 6.000 | not_measured |
| unfiltered/clean | cold_start_p50_ms | not_measured | 0.218 | not_measured |
| unfiltered/clean | cold_start_p95_ms | not_measured | 0.221 | not_measured |
| unfiltered/clean | context_tokens | not_measured | 113.000 | not_measured |
| unfiltered/clean | false_reject_rate | not_measured | 0.000 | not_measured |
| unfiltered/clean | final_output_valid_rate | not_measured | 1.000 | not_measured |
| unfiltered/clean | first_callable_p50_ms | not_measured | 0.382 | not_measured |
| unfiltered/clean | first_callable_p95_ms | not_measured | 0.640 | not_measured |
| unfiltered/clean | recovery_calls_per_task | not_measured | 0.000 | not_measured |
| unfiltered/clean | runs | not_measured | 2.000 | not_measured |
| unfiltered/clean | task_success_rate | not_measured | 1.000 | not_measured |
| unfiltered/clean | wrong_route_rate | not_measured | 0.000 | not_measured |
| unfiltered/hard_negative | calls_per_task | not_measured | 6.667 | not_measured |
| unfiltered/hard_negative | cold_start_p50_ms | not_measured | 0.183 | not_measured |
| unfiltered/hard_negative | cold_start_p95_ms | not_measured | 0.209 | not_measured |
| unfiltered/hard_negative | context_tokens | not_measured | 211.000 | not_measured |
| unfiltered/hard_negative | false_reject_rate | not_measured | 0.000 | not_measured |
| unfiltered/hard_negative | final_output_valid_rate | not_measured | 1.000 | not_measured |
| unfiltered/hard_negative | first_callable_p50_ms | not_measured | 0.454 | not_measured |
| unfiltered/hard_negative | first_callable_p95_ms | not_measured | 0.749 | not_measured |
| unfiltered/hard_negative | recovery_calls_per_task | not_measured | 0.000 | not_measured |
| unfiltered/hard_negative | runs | not_measured | 3.000 | not_measured |
| unfiltered/hard_negative | task_success_rate | not_measured | 1.000 | not_measured |
| unfiltered/hard_negative | wrong_route_rate | not_measured | 0.000 | not_measured |

### Not measured here

- `desktop_automation_success_rate` — Requires a desktop session and a DCC-CUA provider; no host is attached.
- `gateway_rest_round_trip_ms` — Requires a running gateway; the in-process dispatcher exercises the same call path without HTTP.
- `licensed_host_acceptance` — Not a host acceptance run; see the production acceptance matrix.
- `real_host_cold_start_ms` — Requires a licensed DCC host; this harness measures the in-process catalog only.
