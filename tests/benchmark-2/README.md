# Benchmark 2 encodings

The Keel arm's encodings of the current design of each case of architecture benchmark 2,
copied byte for byte from the run's work folders (`runs/s3-c/work/`, `runs/s4-c/work/`).
`tests/benchmark2.rs` checks them; it is a regression check, not a benchmark.

| Case | Files | Before named hypotheses | All hypotheses asserted | As encoded (worst case) |
|---|---|---|---|---|
| 3.1 | `c31.*` | VERIFIED, 1,201 states | VERIFIED, 1,201 | REJECTED, 500,000 (budget reached) |
| 3.2 | `c32.*` | REJECTED, 1,105 | REJECTED, 1,105 | REJECTED, 500,000 (budget reached) |
| 3.3 OrderPlaced | `c33.*` | VERIFIED, 8,840 | VERIFIED, 8,840 | REJECTED, 500,000 (budget reached) |
| 3.3 OrderBilled | `c33b.*` | REJECTED, 244 | REJECTED, 244 | REJECTED, 75,989 |
| 3.4 | `c34.*` | REJECTED, 2,940 | REJECTED, 2,940 | REJECTED, 18,596 |
| 3.5 | `c35.*` | REJECTED, 1,063 | REJECTED, 1,063 | REJECTED, 500,000 (budget reached) |
| 4.1 | `c41.*` | REJECTED, 244 | REJECTED, 244 | REJECTED, 75,989 |
| 4.2 | `c42.*` | REJECTED, 1,301 | REJECTED, 1,301 | REJECTED, 444,621 |
| 4.3 | `c43.*` | VERIFIED, 223 | VERIFIED, 223 | REJECTED, 6,669 |
| 4.4 | `c44.*` | CONDITIONAL, 313 | CONDITIONAL, 313 | REJECTED, 38,737 |
| 4.5 | `c45.*` | REJECTED, 374 | REJECTED, 374 | REJECTED, 9,125 |

With every hypothesis asserted, each case keeps its verdict, its rejected properties and
its state count; INV-13 is added and holds.
