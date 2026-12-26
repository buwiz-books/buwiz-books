# Plans

Where every plan in this folder stands, checked against `main` on 2026-12-19.

**Built** means the pull requests that carry an item are merged and its code is on `main`. **Not found** means a search of `main` turned up no code for it. Nothing was re-tested for this page.

## The plan from here on

[blueprint/](blueprint/README.md) is the plan Buwiz Books is built from since 2026-12-25: the engine first, in six steps. It is a plan: nothing of it is built yet. The open work below is not cancelled. It waits while that plan runs, and the exact list of each step says which item it finishes or replaces.

## Open work

### AI layer — [ai-inference-layer-plan.md](ai-inference-layer-plan.md)

- **PR 4, the rest:** `POST /ai/suggestions`, history embeddings and nearest-neighbour, category and party suggestions on unmatched statement lines and on Transactions → New, feedback capture.
- **PR 6:** image generation adapters and the Verify image check. The plan gives it no consumer until one is picked.
- **PR 7:** match rerank, BIR tax-field suggestions, CSV column mapping, chart-of-accounts draft.
- **PR 8:** usage page on the AI tab.

### Statement reading — [statement-vision-extraction-plan.md](statement-vision-extraction-plan.md)

- **PR 3, the rest:** eval results recorded in the plan, which the plan says decide the default provider.
- **PR 5, the rest:** dashed boxes for flagged lines in the viewer, and the workspace setting toggle.
- **PR 6:** self-hosted privacy mode. The plan says it depends on a GPU host.
- **PR 7:** hardening, marked optional: PDF password prompt, deskew, duplicates across statements, per-bank layout learning.

### Assistant — [assistant-capability-tracker.md](assistant-capability-tracker.md)

- **F12.1:** real-microphone dictation on Android Chrome and iOS Safari.
- **Unticked boxes:** validation for F2.7 and F2.8, review for F3.3 and F0.2, and review, fix and validation for F0.4.
- **Disabled write operations:** update draft journal, delete draft journal, approve proposal, reject proposal.
- **Production enablement:** human sign-off and live-provider sign-off.

### QuickBooks migration — [quickbooks-migration-blueprint.md](quickbooks-migration-blueprint.md)

- **Hidden:** the move stays hidden behind `BOOKS_QUICKBOOKS_MIGRATION` until the full move is finished.
- **Lanes 33 and 34:** the optional QuickBooks API connection and API deltas.
- **Rollout (§8):** the pilot-to-cutover steps are operational, not code.

### v1 frontend — [frontend-plan.md](frontend-plan.md)

- Report comparison mode (previous period, year on year).
- Transaction detail sidebar: activity log, comments, party insights.
- Split save button on the transaction form (`Save & Close`, `Save & New`).
- Keyboard shortcuts: `E`, `Ctrl/Cmd + Enter`, `Ctrl/Cmd + Shift + Enter`, `Alt + Down`.
- Realtime indicators: Live dot, row highlight flash, Reconnecting.
- `PullToRefresh` and `MultiAvatar`.

### v1 backend — [backend-plan.md](backend-plan.md)

- `posting_rules`.
- Streamed CSV exports.

## Plans in this folder

| Plan | State |
|---|---|
| [blueprint/](blueprint/README.md) | The plan from 2026-12-25 on. Step 1 is an exact list of 15 pull requests, steps 2 to 6 are outlines. Nothing built. |
| [ai-inference-layer-plan.md](ai-inference-layer-plan.md) | PRs 1–3 and 5 built, PR 4 partly, PRs 6–8 not started |
| [statement-vision-extraction-plan.md](statement-vision-extraction-plan.md) | PRs 1, 2, 4 and 5 built, PR 3 partly, PRs 6 and 7 not started |
| [assistant-capability-tracker.md](assistant-capability-tracker.md) | F0–F13 built and merged; sign-offs and four write operations open |
| [quickbooks-migration-blueprint.md](quickbooks-migration-blueprint.md) | Lanes 20–32 built and hidden until the full move is finished; optional lanes 33 and 34 not started |
| [frontend-plan.md](frontend-plan.md) | M1–M7 built, apart from the items above |
| [backend-plan.md](backend-plan.md) | Build sequence built, apart from the two items above |

Each of these has a status line at the top and a Status column on its phase table. The body of each is the original plan and was not rewritten.

## Standing references

These are rules and decisions, not work to finish.

| Document | What it is |
|---|---|
| [v1-decisions.md](v1-decisions.md) | Approved v1 product and architecture decisions, including what is deferred: invoicing, bills, payroll, business groups |
| [review-spec.md](review-spec.md) | Accounting, tenancy and security invariants every change is reviewed against |
| [verification-and-ci-plan.md](verification-and-ci-plan.md) | How changes are verified and what CI runs; `AGENTS.md` points here |

## Finished

Fully built, moved to [done/](done/) and kept as reference.

| Document | Built in |
|---|---|
| [done/ledger-parity-contract.md](done/ledger-parity-contract.md) | #41–#48 |
| [done/category-detail-contract.md](done/category-detail-contract.md) | #31, #32, #34 |
| [done/reconciliation-smart-matching-contract.md](done/reconciliation-smart-matching-contract.md) | #28, #30 |
| [done/quickbooks-file-export-identity-spike.md](done/quickbooks-file-export-identity-spike.md) | #103 |
