# Books assistant · TMP-aligned capability audit and serial build tracker

**Revision 3.2 · 15 Dec 2026 · Implementation tracker.** Extends the [AI-native plan](https://github.com/buwiz-books/buwiz-books/blob/devin/1797238586-ai-native-plan/docs/plans/ai-native-plan.md) (Rev 2, P1–P3 in particular) and adopts the **Tool Mapping Protocol** from [buwiz-bot/tmp](https://github.com/buwiz-bot/tmp) (Draft 0.4). This revision plans the harness, not permission to implement it or enable writes.

Rules carried over: **Books calculates and enforces; AI interprets and explains. A suggestion never grants permission.** From TMP: **if an operation or token cannot be resolved, fail closed. "Not mapped" beats a confident guess.**

**Decision:** Make [F5](#f5--minimal-books-ai-harness-rev-2-p23) a small intent adapter, not a second agent system. **F2** owns input resolution, **F3** owns execution and evidence, **F4** supplies guided input, **F5** supplies ordinary language, and **F6** owns server approval. Both paths meet before resolution. See [the probe and worked cases](#36--minimal-harness-design).

## Resume here

**Status · 19 Dec 2026:** Everything in this tracker is merged to `main`: F0 (#127, #128, #134, #164) and F1–F13 (#132–#156). Assistant work built after it is on `main` too and has no rows here: the ledger query work M1–M5 (#157–#161), gated draft journal writes P6 (#162, #163), the durable scope, cancellation and memory stores (#165) and gated reconciliation match writes P7 (#174, #175). The handover below was written on 16 Dec, before the stack merged, and is kept as history. Still open:

- **F12.1** — dictation on a real microphone on Android Chrome and iOS Safari has not been recorded.
- **Unticked boxes in §5** — validation for F2.7 and F2.8, review for F3.3 and F0.2, and review, fix and validation for F0.4.
- **Disabled write operations** — `journals.update_draft`, `journals.delete_draft`, `proposals.approve` and `proposals.reject` are still registered as disabled in `src/assistant/tmp.rs`.
- **Production enablement** — the human sign-off and the live-provider sign-off named in the handover below.

**Handover · 16 Dec 2026:** Full stacked Books AI implementation **F7.1–F13.5** is built, verified, and stacked cleanly above [PR #141](https://github.com/buwiz-books/buwiz-books/pull/141) through [PR #155][f12-pr] + F13 (`devin/1797444867-assistant-rollout-measurement`), not main. F12 ([PR #155][f12-pr], all 5 Devin Review findings resolved, CI green) and F13 (Rollout & measurement verification suite: `tests/assistant_rollout_measurement.rs` for F13.1–F13.3, `resources/js/components/assistant/rollout.test.ts` for F13.4, and desktop + 390px no-model Chrome E2E on Manila Trading for F13.5) are complete. **Remaining human-gated / hardware-gated items before production activation:** (1) physical Android Chrome & iOS Safari mic recording for F12.1; (2) full live-provider (Claude + SubQ Savant) V1–V7 rollout sign-off across Rev 2 pages 01–16; (3) human review & merge of the PR stack (#141–#156). All operations remain preview-only in production with zero financial writes enabled.

**New account:** Connect this repository and use the [repo blueprint from PR #139](https://github.com/buwiz-books/buwiz-books/blob/ef5d4629fcd08ac27a339733e8e432b91c484b86/.devin/blueprint.yaml) in Devin environment settings before building the snapshot. It is separate from this stack. The NVIDIA step installs a driver, not a GPU. Start PostgreSQL and run outstanding migrations on the feature branch before using the demo. Leave the pilot off except on a dedicated local preview. For HTTPS preview use built assets without a stale `public/hot`. Read AGENTS.md, §3.6, F7 and the continuation log before editing.

**Source of truth:** Update this tracker on the active Books feature branch, not just in a chat attachment. For each change, commit and push a checkpoint to that PR branch. Record what changed, what was verified, and what remains in the continuation log. Leave pending checks unchecked. When starting the next feature, carry this file forward from the latest branch in the series.

## 1. Implementation baseline at F1

Checked [Books main](https://github.com/buwiz-books/buwiz-books/tree/3ad74e781bbcb701dee495c2c3de4a1c11993e2c), [F1 branch](https://github.com/buwiz-books/buwiz-books/tree/0d80139c74f7a0c02405e64aa01ebc254f7f3533), [plan](https://github.com/buwiz-books/buwiz-books/blob/f97a25a0b68f6ac818c857458f1a51c4f68d3d3b/docs/plans/ai-native-plan.md) and [TMP](https://github.com/buwiz-bot/tmp/tree/6bac8661980f118fa8ad18a1657feba33690424e). The launcher, Markdown, local cards and voice work landed in [PR #128](https://github.com/buwiz-books/buwiz-books/pull/128). [PR #134](https://github.com/buwiz-books/buwiz-books/pull/134) addresses Ledger clearance. [PR #132](https://github.com/buwiz-books/buwiz-books/pull/132) is a draft, not on main: eight role-filtered previews, **zero executable operations**. The interactive composer is a prototype, not evidence of provider, policy or ledger integration.

## 2. Capability audit at F1

✅ done · 🟡 partial · ❌ missing

| Capability | Backend at baseline | Frontend at baseline | Status |
|---|---|---|---|
| Threads / new session | Stateless handler | In-memory threads + per-thread queue; lost on reload | 🟡 |
| Tool / function calls | Gateway has `Ai::json`, `AiTool`, `Ai::complete`; assistant uses `Ai::text` with no tools. No verified operation handlers yet. | Preview only on F1; no run steps | 🟡 |
| Token → context resolution | None. Only user-picked snapshots (`@` browses items registered on Transactions pages) | `@` picker, Transactions only | 🟡 |
| Guided chat | None | Palette of client commands only | ❌ |
| Codemode / multi-step | None | None | ❌ |
| Memory | None (telemetry only) | Replays last 4 answers (Rev 2 P3.3 regression) | ❌ |
| Subthreads / subagents / background | Jobs exist, none for assistant | None | ❌ |
| Verified financial answers | None | `Financial` card echoes an attached snapshot | ❌ |
| Markdown + internal links | Prompt-guided | Safe renderer, page-level allowlist, no record positions | 🟡 (#128) |
| Generative UI | Prompt allows one `books` card | json-render 0.24 catalog: `Financial`, `Choice`, `Approval` | 🟡 (#128) |
| Permission approval | Role gate only | Client-only one-time approval | 🟡 (#128) |
| Choice + custom answer | — | Single/multi/custom/dismiss | ✅ (#128) |
| Voice / live / read-aloud | — | Dictation, continuous live dictation, per-reply read-aloud; no conversation loop; real mic unverified | 🟡 (#128) |

## 3. TMP inside Books

### 3.1 Concept mapping

| TMP term | Books meaning | Example |
|---|---|---|
| Operation | A named, typed Books read (later: staged action) | `ledger.account_activity` |
| Surface | Where it executes | `sql` (fixed template under RLS), `service` (existing Rust report/ledger service), `workflow` (ordered operations), `ui` (local navigation/focus) |
| Parameter | Typed input with a **token kind** | `$account:1010`, `$period:2026-12` |
| Resolver | Turns a token into candidates and a verified context object | `books:accounts`, `books:periods` |
| Effect / risk / approval | Gate before invoke | `read_only/low/not_required`; `draft_write/high/required` |
| Output policy | Shapes the result for UI and model | `metric_card`, `ranking`, `journal_list`, `json_projection` |
| Evidence | Why the operation map is trusted | parity test vs page service, human review |
| Run envelope | Result + provenance | operation ID, resolved tokens, summary, omitted counts, invocation ID |
| `last-resolve` | Follow-up scope | short-lived server scope token per thread (fixes P3.3) |

### 3.2 Tokens (one grammar for user and agent)

`!` starts guided actions; `/` is for skills or existing command aliases, `@` for context and `#` for accessible threads/channels. `$name:value` represents a field **within one action**. Store typed parts keyed by action instance, not parsed display strings. Show removable labels, never raw secrets. These examples are illustrative, not instructions to construct a request from text.

| Token | Resolver | Data source | Provenance |
|---|---|---|---|
| `@view` | `view:current` | Applied page state (account, period, filters, active tab) | verified after server re-read |
| `$account:1010` / `$category:utilities` | `books:accounts`, `books:categories` | SQL template under `with_workspace_context` | verified |
| `$period:2026-12`, `$period:this-quarter` | `books:periods` | Workspace timezone + `fiscal_year_start_month` | verified |
| `$journal:JE-000014` | `books:journals` | SQL template | verified |
| `$party:…`, `$department:…`, `$location:…` | `books:reference` | SQL template | verified |
| `$report:profit-loss` | `books:reports` | `Reports::*` services | verified |
| `$reconciliation:…`, `$proposal:…`, `$rule:…` | `books:reconciliations`, `books:proposals`, `books:rules` | Existing read projections | verified |
| `@file:…` | `attachment:files` | Existing PNG/JPEG path; other formats require separate support | **unverified** |
| `@text:…` / `@row:…` | `attachment:snapshots` | Pasted text or page snapshot (today's attachments) | **unverified** |
| `@memory:…` | `memory:preferences` | User-approved preferences | user-stated |

Every resolver implements two calls:
- `candidates(prefix, ctx) → [{value, label, detail}]` for completion and choice cards.
- `resolve(value, ctx) → {kind, id, label, data, provenance, version}`, or `not_mapped` / `ambiguous(candidates)` / `denied`.

The same calls serve the **guided chat UI** and the **agent**. Only Books sees internal IDs and runs the resolvers. Model suggestions are not resolved values.

### 3.3 Proposed operation after parity checks (illustrative, not the F1 wire format)

```json
{
  "id": "ledger.account_activity",
  "surface": "service",
  "intent": ["total transactions", "activity", "how much in", "cash in bank"],
  "parameters": [
    {"name": "account", "kind": "account", "required": true, "resolver": "books:accounts", "default": "@view"},
    {"name": "period", "kind": "period", "required": true, "resolver": "books:periods", "default": "@view"},
    {"name": "status", "kind": "enum", "values": ["posted", "draft"], "default": "posted"}
  ],
  "policy": "WorkspacePolicy::draft_journals",
  "effect": "read_only", "risk": "low", "approval": "not_required",
  "limits": {"max_days": 366, "max_refs": 10, "max_bytes": 32768},
  "output_policy": {"mode": "metric_card", "evidence": "journal_list"},
  "metric_version": 1,
  "preview_only": false, "enabled": true, "verified": true,
  "evidence": ["parity:ledger_page", "human_review"]
}
```

### 3.4 One flow, two drivers

```text
! guided / Total / typed choice ────────────────────┐
Ordinary question → exact match or one AI proposal ─┴→ IntentDraft
    → Books: permitted operation → resolve typed fields → validate scope
        missing or ambiguous → inline field → resume draft, not the model
        unavailable or denied → stop
        restricted → stop until enabled and explicitly approved
        ordinary read → reauthorize → fixed handler → evidence → result card
```

Keep list, complete, resolve and invoke as **Books functions**, not four model tools. No model-visible execution handle, unconstrained loop, second registry, provider SDK or separate service. Native function calling is a possible alternative transport later, not a requirement for F5.

### 3.5 What is **not** ported from `tmp-agent`

`/execute` (shell), `/db/query` (free SQL), `/read_file` and `/write_file` (filesystem) and untyped prompt subagents conflict with Rev 2 and Books tenancy. Books gets the protocol and registry, not those endpoints. The `tmp-core` resolver also runs shell commands and has no license file, so Books implements the protocol natively with JSON-compatible records and shared conformance fixtures rather than depending on the crate.

### 3.6 · Minimal harness design

**Probe: what to keep and what to change**

| Observed boundary | Implementation decision |
|---|---|
| [Chat handler](https://github.com/buwiz-books/buwiz-books/blob/0d80139/src/http/handlers/assistant.rs#L32-L92) strictly parses legacy snapshots/history/images and calls `Ai::text`. | Preserve that route and contract. Put a strict versioned branch before constructing the legacy prompt. F5 is a small Rust module under `src/assistant`, not logic in the HTTP handler. |
| [Gateway](https://github.com/buwiz-books/buwiz-books/blob/0d80139/src/ai/mod.rs#L97-L200) already handles structured replies, repair, fallback and invocation accounting. [Rules scans](https://github.com/buwiz-books/buwiz-books/blob/0d80139/src/business_rules/scans.rs#L88-L110) check typed replies against source data. | Follow that pattern with `Ai::json`, `AiCapability::Text`, a dedicated task name and a registry-derived schema. [Generic parsing](https://github.com/buwiz-books/buwiz-books/blob/0d80139/src/ai/mod.rs#L444-L453) accepts JSON inside prose. Enforce strict whole-response parsing for planning only, not a global behavior change. |
| [F1 registry](https://github.com/buwiz-books/buwiz-books/blob/0d80139/src/assistant/tmp.rs#L323-L345) separates previews from permitted operations. [Client v1](https://github.com/buwiz-books/buwiz-books/blob/0d80139/resources/js/components/assistant/operations.ts) requires preview flags. | Keep v1 closed. Project a separate, versioned runnable catalog from the same registry, filtered by active role, policy, handler availability and evidence. Never promote a preview by changing client flags. |
| [Threads](https://github.com/buwiz-books/buwiz-books/blob/0d80139/resources/js/components/assistant/threads.ts#L74-L112) turn Choice answers into new questions and replay recent replies. | TMP clarification must instead submit a typed selection against the original turn. Keep the old Choice path for ordinary conversation. Exclude verified answers, pending drafts and evidence from provider history **before** the first read ships. |
| [TMP resolve result](https://github.com/buwiz-bot/tmp/blob/6bac866/tmp-core/src/resolve.rs#L7-L36) distinguishes parameter sources and gate metadata. | Keep that separation, not the executable command string. Only Books constructs the gate, computes amounts and supplies links or card types. |

**One proposed turn contract**

Use a single `plan(question, allowed_operations, scope_choices)` function with no permissions or domain service handles. The caller owns state: `draft → needs_input → ready → result`, or a terminal stop. Skip `needs_input` if complete. Do not hold a worker open between messages.

1. **Entry.** Reuse `POST /w/{slug}/assistant/messages`. Legacy bodies stay unchanged. For v2, ordinary typed messages enter `question` without a mode toggle; explicit actions use `operation`; `resume` supplies a pending handle plus typed answers; `follow_up` uses a verified scope reference. Keep explicit snapshot/vision chat separate. Mixed requests ask the user to separate the attachment from a verified calculation. Reject unknown combinations. Capture applied view and thread at enqueue, not after navigation.
2. **Route locally first.** An explicit action, an exact unambiguous phrase or a scoped continuation needs no model. Suggestions from a fuzzy match require confirmation. For unresolved intent only, send the current question, a short list of allowed operation descriptions/field names and opaque scope choices. No history, account lists, raw filters, attachments, balances or credentials. If there are no eligible operations, do not call the planner. For clearly conversational questions retain plain chat; never downgrade an unresolved financial request to a guessed answer.
3. **Plan once.** Accept exactly one of `propose`, `clarify` or `unsupported`. A proposal carries one allowed operation key and parameter hints referencing literal words from the question or server-issued scope choices. Validate field membership, uniqueness, source spans and types. No model-generated IDs, computed dates, amounts, permissions, links or executable payloads. Example below. Malformed output, multiple operations or an unsupported request → a Books chooser or unavailable state, not free-form financial prose.
4. **Resolve in Books.** Both paths build the same `IntentDraft`. Use explicit user input first, then relevant confirmed view or last verified scope as appropriate. Ask on conflicting scopes, missing fields or ambiguous names; never choose a fuzzy match silently. A view is a hint until re-read. Validate required fields, cardinality, date bounds and allowed filters. Never silently drop a filter. A guided field remains editable even when the page suggests a value.
5. **Pause without a model loop.** `choose` contains the missing field specifications and permitted candidates from F2, plus an opaque, short-lived server-verifiable draft reference. Bind it to actor, workspace, thread, turn, operation/version, normalized inputs, view version and expiry. No open database transaction while waiting. On resume, reauthorize, verify the handle and re-resolve custom answers. Reject stale, mismatched or replayed submissions; dismiss cancels. No second inference, no automatic memory and no need for durable threads in F5.
6. **Execute or stop.** One F3 dispatcher rechecks policy, live membership, scope, handler, evidence, limits and F1 gate in workspace context. `denied` never becomes a request for approval. Ordinary reads need no approval. Fail closed for elevated/high-risk or mutating operations until F6 and explicit feature authorization; approval cannot enable a disabled action. Return server-built results and citations, not a second narration call. Emit only safe correlation IDs, policy outcome, durations, counts, versions and provider attempt IDs.

Example of the **entire allowed model contribution** for “Show activity for Cash in Bank this month” if exact routing fails:

```json
{
  "kind": "propose",
  "operation": "ledger.account_activity",
  "hints": [
    {"field": "account", "source": "question", "text": "Cash in Bank"},
    {"field": "period", "source": "question", "text": "this month"}
  ],
  "unused": []
}
```

Books resolves the account under workspace permissions, turns “this month” into the actual dates using the workspace clock and applies the declared status default. If two accounts match, show only that picker. **The model never sees the candidate records.**

**Cost and reliability.** A question gets one logical plan of at most two provider HTTP attempts in 10 seconds (20 seconds with a reasoning model), including retries, schema fallback and repair. When a `codemode.query` proposal comes back without its query plan, as with every reasoning model, one more logical plan of at most two attempts writes it. All model calls of a turn share one limit of 25 seconds, so Books can answer before the 30-second request limit. Enforce the shared cap in the gateway/transport, not just the caller: the current gateway can retry per candidate and the [compatible adapter](https://github.com/buwiz-books/buwiz-books/blob/0d80139/src/ai/providers/openai.rs#L10-L17) can retry without native schema. Reuse [existing reservations](https://github.com/buwiz-books/buwiz-books/blob/0d80139/src/ai/usage.rs), rate limits and authorized model chains. No DB transaction during inference. Disable planning independently of direct reads. Provider outage, timeout, cancellation or quota must not trigger a different financial answer or late execution.

**Parity cases to run before enabling F5**

| User action | Expected Books behavior | Logical AI plans |
|---|---|---|
| `! Category activity` → `$utilities` → `$period` | Guided inputs only. Missing required fields block Run. | 0 |
| Ordinary request with the same explicit scope | Same normalized arguments, handler, result, evidence and permissions as guided; assert both paths with a fixed clock. | 0 if exact, otherwise 1 |
| Ambiguous account; user chooses a match | Only authorized options; apply to the original pending turn. Dismissal runs nothing. | 0 additional |
| “Compare previous period” | Resolve `analysis.compare` against the verified scope of an earlier result. Without one, answer `unavailable` with `reason: needs_result`, not a picker: the page tells the user to run an activity first. | 0–1 |
| User asks for two operations | Do not drop one or infer an execution order. Ask which to start; multiple explicit guided actions keep separate fields and gates. Dependent chains wait for F8. | At most 1 |
| “Change this entry” or elevated command | No effect in the pilot. Later, only an authorized, enabled operation may present a server-bound review. | No model approval |
| Unknown operation, preview, expired scope, role change, provider disabled | No unauthorized call, no leakage; distinguish empty, denied, unavailable and needs-input. Direct permitted reads still work without AI. | 0 when already known |

## 4. Decisions (defaults proposed)

| # | Decision | Default |
|---|---|---|
| D0 | Implement TMP natively in Books vs depend on `tmp-core` | Native module `src/assistant/tmp/`, JSON-compatible records, shared fixtures |
| D1 | Codemode | TMP `workflow` surface: ≤4 typed operations, no code execution |
| D2 | Server thread persistence | Questions, tokens and run envelopes (no financial result bodies), RLS, 30-day retention |
| D3 | Memory | `@memory` tokens created only via approval |
| D4 | Subagents | Background runs on the existing `ai` queue that open as child threads |
| D5 | Writes (P6) | Operations with `effect != read_only` stay disabled until P6 authorization; gate is built now |
| D6 | Minimal harness | One structured intent, no model tool loop. Revisit native tools only if F13 shows a concrete gain on the same fixtures, with equivalent authorization and attempt limits. |

## 5. Serial build tracker

One feature at a time, **BE then FE**, one PR per feature (stacked if the previous is unmerged). Columns move left→right: **Done · Reviewed · Fixed · Validated · PR**. FE validation = tests + browser screenshot + recording. BE validation = full relevant `cargo test`.

### F0 · Land existing work (Rev 2 P0)

| ID | Side | Task | Acceptance | Done | Rev | Fix | Val | PR |
|---|---|---|---|---|---|---|---|---|
| F0.1 | FE | Merge [PR #128](https://github.com/buwiz-books/buwiz-books/pull/128) | No `Pin` in `main` build | [x] | [x] | [x] | [x] | [x] merged |
| F0.2 | BE | Merge [PR #127](https://github.com/buwiz-books/buwiz-books/pull/127) (new commits by fullstackcrabs to review) | Blueprint fallback removable | [x] | [ ] | [x] | [x] | #127 merged |
| F0.3 | FE | P0.2 navbar badge for running/ready; Escape returns focus | Badge reveals no answer text | [x] | [x] | [x] | [x] | PR #164 |
| F0.4 | FE | P0.3/P0.4 Ledger footer clearance; 320–1440px, dark, long names | Footer always readable/clickable | [x] | [ ] | [ ] | [ ] | #134 merged |

### F1 · TMP registry core

| ID | Side | Task | Acceptance | Done | Rev | Fix | Val | PR |
|---|---|---|---|---|---|---|---|---|
| F1.1 | BE | `src/assistant/tmp.rs`: static registry, typed policies, parameters, limits, evidence, preview validation | Draft ops never invokable | [x] | [x] | [x] | [x] | [#132](https://github.com/buwiz-books/buwiz-books/pull/132) merged |
| F1.2 | BE | Registry invariant tests; actual resolver failure paths belong to F2 | Preview and effective approval rules tested | [x] | [x] | [x] | [x] | [#132](https://github.com/buwiz-books/buwiz-books/pull/132) merged |
| F1.3 | BE | `GET /w/{slug}/assistant/operations` v1 previews filtered by policy | Viewer/outsider see none | [x] | [x] | [x] | [x] | [#132](https://github.com/buwiz-books/buwiz-books/pull/132) merged |
| F1.4 | FE | `operations.ts` preview schema and role-aware palette | Preview drafts cannot send to AI | [x] | [x] | [x] | [x] | [#132](https://github.com/buwiz-books/buwiz-books/pull/132) merged |

### F2 · Token resolvers (context from DB, services, files, text)

| ID | Side | Task | Acceptance | Done | Rev | Fix | Val | PR |
|---|---|---|---|---|---|---|---|---|
| F2.1 | BE | Resolver trait (`candidates`, `resolve`) + `books:accounts`, `books:categories` (ID, number, exact name; ambiguity → candidates with code + parent) | No fuzzy auto-pick; foreign IDs `denied` | [x] | [x] | [x] | [x] | [#135](https://github.com/buwiz-books/buwiz-books/pull/135) merged |
| F2.2 | BE | `books:periods` normalizes month, fiscal quarter, day or list of inclusive date pairs; `view:current` verifies applied scope | Workspace clock, fiscal boundary, leap day, relative “this month” through today. Reject incomplete, reversed, duplicate or over-limit ranges. Never double-count or silently merge. | [x] | [x] | [x] | [x] | [#135](https://github.com/buwiz-books/buwiz-books/pull/135) merged |
| F2.3 | BE | `books:journals`, `books:reference`, `books:reports` | RLS + policy per resolver | [x] | [x] | [x] | [x] | [#135](https://github.com/buwiz-books/buwiz-books/pull/135) merged |
| F2.4 | BE | `attachment:files`, `attachment:snapshots` wrap existing image/snapshot limits, tagged `unverified` | Never mixed into verified totals | [x] | [x] | [x] | [x] | [#135](https://github.com/buwiz-books/buwiz-books/pull/135) merged |
| F2.5 | BE | `POST /assistant/tokens` (complete) and `POST /assistant/tokens/resolve` sub-resources; strict bodies | V2 role matrix passes | [x] | [x] | [x] | [x] | [#135](https://github.com/buwiz-books/buwiz-books/pull/135) merged |
| F2.6 | BE | Extend field metadata with allowed control, min/max, repeatability, supported period modes and range limits. Use the same contract for both drivers. | Single-period handlers reject lists explicitly. Cap aggregate days and range count per operation. | [x] | [x] | [x] | [x] | [#135](https://github.com/buwiz-books/buwiz-books/pull/135) merged |
| F2.7 | FE | Shared picker and removable tags for `$` values; `@` stays context. Period starts in the current workspace year; edit restores selection. | One picker at a time. Month, quarter, date and editable range list. Add/remove pairs; Apply blocked on error. Keyboard, touch and screen reader. | [x] | [x] | [x] | [ ] | [#135](https://github.com/buwiz-books/buwiz-books/pull/135) merged |
| F2.8 | FE | Capture applied `AssistantSource.view` at enqueue on Ledger, Accounts, Category detail, Financials and Dashboard | No unsaved or pending filters; suppress stale responses | [x] | [x] | [x] | [ ] | [#135](https://github.com/buwiz-books/buwiz-books/pull/135) merged |

**F2 evidence · 15 Dec 2026:** 737 Rust and 127 frontend tests passed locally. [Desktop and 390 px recording](https://app.devin.ai/sessions/d3521f36334f4b65a6af15a241807294?testRecording=a7fa2e00-4397-480a-8928-ea6c5acd281b): physical keyboard from an empty composer, direct `$util`, isolated Period and Include children pickers, Apply, Cancel and reopen. While selecting a value, hide action tags, other fields, `$ Values` and Review. Cancel discards only the current edit. Ledger applied scope checked in Chrome; other page integrations still need full browser coverage, plus physical touch and screen-reader checks. No model calls or financial writes.

### F3 · First operations + run envelope

| ID | Side | Task | Acceptance | Done | Rev | Fix | Val | PR |
|---|---|---|---|---|---|---|---|---|
| F3.1 | BE | `ledger.account_activity` on `ledger_read` predicates, distinct journal counts | Cash in Bank Dec: 5 journals, ₱192,900/₱86,350, net ₱106,550 | [x] | [x] | [x] | [x] | [#136][f3-pr] merged |
| F3.2 | BE | `accounts.category_activity` on `CategoryActivity::summary` | Utilities ₱15,000 vs bank ₱16,800 | [x] | [x] | [x] | [x] | [#136][f3-pr] merged |
| F3.3 | BE | One internal dispatcher for both paths. Advertise runnable operations separately from v1 previews only after parity tests and human review. Gate and reauthorize each invocation, shape evidence and as-of time. | Unknown, preview, missing handler, unverified, disabled, restricted and unauthorized operations cannot run. No separate model-facing run endpoint. | [x] | [ ] | [x] | [x] | [#136][f3-pr] merged |
| F3.4 | BE | Strict v2 messages: `operation`, `question`, `resume`, `follow_up`; result kinds `result`, `choose`, `empty`, `unavailable`, `denied`. Issue actor-bound short-lived draft/scope refs per §3.6. | Legacy request unchanged. Unsupported modes fail closed. No history or evidence in the planner payload. Safe duplicate resume and expiry tests. | [x] | [x] | [x] | [x] | [#136][f3-pr] merged |
| F3.4a | FE | Validate v2 envelopes and separate verified turns from legacy `history()` before enabling direct reads | Switching back to chat cannot replay amounts, evidence, draft handles or typed answers | [x] | [x] | [x] | [x] | [#136][f3-pr] merged |
| F3.5 | FE | Run step row: operation, resolved tokens, running/done/failed, elapsed; expand for params | Works with AI disabled | [x] | [x] | [x] | [x] | [#136][f3-pr] merged |
| F3.6 | FE | Catalog `Metric` card from envelope; drill-down links from typed targets with filters + row anchor; inline journal list fallback | Model cannot set a figure or URL | [x] | [x] | [x] | [x] | [#136][f3-pr] merged |

[f3-pr]: https://github.com/buwiz-books/buwiz-books/pull/136

**F3 pilot evidence · 15 Dec 2026:** 743 Rust and 130 frontend tests passed locally. [Chrome reads and source links](https://app.devin.ai/sessions/d3521f36334f4b65a6af15a241807294?testRecording=f9406533-2e21-4c9e-b091-8ab35c9a1acf) and [390 px fix and retest](https://app.devin.ai/sessions/d3521f36334f4b65a6af15a241807294?testRecording=214e5d46-6f33-466c-84a6-869550bec611). Permission denial verified by HTTP, not a viewer browser session. A split-line fixture verified 12 journals counted, 10 cited, 2 omitted. No model calls or demo financial writes.

**Pending release review:** human sign-off on both operations before production enablement. `BOOKS_ACTIVITY_PILOT` is local-only. Five-minute draft/scope references are single-use and process-local; another worker or restart requires a fresh read. Decide shared storage before multi-worker rollout.

**Release boundary:** F3 can ship direct reads only after the F2 policy tests and F3 history isolation pass. Keep `question` disabled until F5. The shared draft is a typed data contract in F3; F4 adds the direct builder and F5 adds the language adapter.

### F4 · Guided chat

| ID | Side | Task | Acceptance | Done | Rev | Fix | Val | PR |
|---|---|---|---|---|---|---|---|---|
| F4.1 | BE | Build a shared `IntentDraft` from explicit operations or exact matches. Use ranking for suggestions only. Validate each independent action in one message. | No inference; no fuzzy auto-pick. Reject incomplete batches before running any action. | [x] | [x] | [x] | [x] | [#137][f4-pr] merged |
| F4.2 | FE | `!` → action → `$` field or value; keep focus, highlight best match, Enter to choose. Suggest view values without silently consuming fields. | No Tab; list above fixed composer, horizontal overflow, no repeat of full fields, required/optional labels and red invalid counts. | [x] | [x] | [x] | [x] | [#137][f4-pr] merged |
| F4.2a | FE | Reuse F2 controls per action, including repeated actions in one draft. Block submission on missing or invalid fields. | Fixed count `1/4`, uncapped count only. Editing one action leaves the others intact. | [x] | [x] | [x] | [x] | [#137][f4-pr] merged |
| F4.3 | FE | Preview line (`Cash in Bank · Dec 2026 · Posted`) with Run / Edit; tap **Total** on Ledger opens the same guided run | Zero provider calls | [x] | [x] | [x] | [x] | [#137][f4-pr] merged |

[f4-pr]: https://github.com/buwiz-books/buwiz-books/pull/137

**F4 pilot evidence · 15 Dec 2026:** 745 Rust tests passed (3 ignored), 133 frontend tests passed. [Desktop and 390 px Chrome](https://app.devin.ai/sessions/d3521f36334f4b65a6af15a241807294?testRecording=93232912-03ac-4899-b3dc-49992788c105) verified independent editing, repeated actions, incomplete-action blocking, ordered December results, Ledger totals and suggestions. [Slow catalog retest](https://app.devin.ai/sessions/d3521f36334f4b65a6af15a241807294?testRecording=3492d30d-ff8b-451a-8f8f-ffae3c33f0ab) verified the loading indicator. No AI calls or financial writes in the demo.

**Scope:** One to four independent reads. `!` again or **+ Action** adds a read. Every action must pass validation before Books calculates any totals. Preview-only actions block execution of the whole message. Ledger offers **Posted total** or **Draft total** only for supported applied filters. The F3 production gate still applies. Screen reader and physical touch checks remain open.

### F5 · Minimal Books AI harness (Rev 2 P2.3)

**Start after F2–F4**, with one verified account read and one verified category read. No dependency on native tools, F9 persistence or a second runtime. F6 is a hard prerequisite for any approval-gated execution. Rows replace the earlier F5 loop; they are not additional parallel work.

| ID | Side | Task | Acceptance | Done | Rev | Fix | Val | PR |
|---|---|---|---|---|---|---|---|---|
| F5.1 | BE | Project eligible F3 operations into a narrow planning schema. Add pure routing tests for exact, ambiguous, unsupported, attachment and multi-intent turns. | No second catalog. Empty eligible set → no provider. Explicit and exact reads bypass inference. | [x] | [x] | [x] | [x] | [#140][f5-pr] merged |
| F5.2 | BE | Add `assistant_plan` via the existing gateway with a planner-only strict parser and shared attempt/deadline budget. Integrate existing quota reservations. | Count retries, repairs and fallback HTTP sends. No mixed tools/schema, new credentials or open DB transaction. | [x] | [x] | [x] | [x] | [#140][f5-pr] merged |
| F5.3 | BE | Convert one validated proposal to the same F4 draft. Reject invented source words, unknown fields, multiple proposals and out-of-scope references. | Prose or malformed output never becomes a verified answer. Books resolves actual dates, entities and filters. | [x] | [x] | [x] | [x] | [#140][f5-pr] merged |
| F5.4 | BE | Connect v2 questions to F2 resolve and F3 dispatch. Resume only missing inputs using the bound draft. Recheck policy and cancellation before execution. | No inference on resume. Dismiss, stale view, role change, replay, preview and elevated operation tests. | [x] | [x] | [x] | [x] | [#140][f5-pr] merged |
| F5.5 | BE | Compare the guided and planned paths on identical fixtures; add fake provider, timeout, no-provider, forced-denial and tenant-isolation tests. | Match operation, normalized scope, amounts and evidence, excluding run-specific IDs. No provider sees a verified answer. | [x] | [x] | [x] | [x] | [#140][f5-pr] merged |
| F5.6 | FE | Route ordinary typed questions without requiring `!`; render F2 picker inline for `choose`, scoped to original thread and turn. | Only missing fields requested. Custom values re-resolve; dismissal cancels; choice never becomes a new prose prompt. | [x] | [x] | [x] | [x] | [#140][f5-pr] merged |
| F5.7 | FE | Reuse F3 steps, cards and evidence. Show resolved scope, Edit, retry or guided fallback only when allowed. | Same card for both paths. No fabricated totals, no automatic navigation, no approval from a model card. | [x] | [x] | [x] | [x] | [#140][f5-pr] merged |
| F5.8 | FE | Record desktop and narrow-screen parity runs with demo data: guided, no-model, Claude and SubQ Savant. | Capture provider attempts and input/output token counts, missing-input flow, stop and stale-response behavior. No writes. | [x] | [x] | [x] | [x] | [#140][f5-pr] merged |

[f5-pr]: https://github.com/buwiz-books/buwiz-books/pull/140
[f6-pr]: https://github.com/buwiz-books/buwiz-books/pull/141
[f7-1-pr]: https://github.com/buwiz-books/buwiz-books/pull/142
[f7-2-pr]: https://github.com/buwiz-books/buwiz-books/pull/143
[f7-3-pr]: https://github.com/buwiz-books/buwiz-books/pull/144
[f7-4-pr]: https://github.com/buwiz-books/buwiz-books/pull/145
[f8-1-pr]: https://github.com/buwiz-books/buwiz-books/pull/146
[f8-2-pr]: https://github.com/buwiz-books/buwiz-books/pull/147
[f9-1-pr]: https://github.com/buwiz-books/buwiz-books/pull/148
[f9-3-pr]: https://github.com/buwiz-books/buwiz-books/pull/149
[f9-4-pr]: https://github.com/buwiz-books/buwiz-books/pull/150
[f10-1-pr]: https://github.com/buwiz-books/buwiz-books/pull/151
[f10-2-pr]: https://github.com/buwiz-books/buwiz-books/pull/152
[f11-1-pr]: https://github.com/buwiz-books/buwiz-books/pull/153
[f11-2-pr]: https://github.com/buwiz-books/buwiz-books/pull/154
[f12-pr]: https://github.com/buwiz-books/buwiz-books/pull/155

### F6 · Operation gate (approval)

| ID | Side | Task | Acceptance | Done | Rev | Fix | Val | PR |
|---|---|---|---|---|---|---|---|---|
| F6.1 | BE | Add `approval_required` for eligible restricted actions. Bind approval per actor, workspace, action, payload hash, version, nonce and expiry. Consume once, reauthorize on invoke and audit. | Never accept `user_approved` from model/client. Editing invalidates consent; stale, replayed, expired, revoked and denied actions cannot run. | [x] | [x] | [x] | [x] | [#141][f6-pr] merged |
| F6.2 | BE | Register `effect != read_only` operations as disabled until P6 authorization (D5); local `ui` draft-field op keeps client scope | Cannot be enabled by prompt | [x] | [x] | [x] | [x] | [#141][f6-pr] merged |
| F6.3 | FE | Approval card v2: operation, before/after, required permission, expiry; Approve/Deny; outcome; replaces client-only approval for server ops | Dismiss ≠ consent | [x] | [x] | [x] | [x] | [#141][f6-pr] merged |

### F7 · More operations (Rev 2 P2.2, P3.2)

| ID | Side | Task | Acceptance | Done | Rev | Fix | Val | PR |
|---|---|---|---|---|---|---|---|---|
| F7.1 | BE | `reports.profit_and_loss` | Dec 1–14 net ₱98,500, revenue ₱178,500 | [x] | [x] | [x] | [x] | [#142][f7-1-pr] |
| F7.2 | BE | `ledger.largest_expense`, `ledger.largest_journal` with ties | PO-000014/15 tie; JE-000001 = capital | [x] | [x] | [x] | [x] | [#143][f7-2-pr] |
| F7.3 | BE | `analysis.compare`, `analysis.breakdown` on scope token | “Why lower?” −₱68,970 | [x] | [x] | [x] | [x] | [#144][f7-3-pr] |
| F7.4 | FE | Catalog `Comparison`, `Breakdown`, `Ranking`; action buttons Compare / Break down / Open source / Include drafts | Buttons, not Markdown | [x] | [x] | [x] | [x] | [#145][f7-4-pr] |

### F8 · Workflow surface (safe codemode) — D1

| ID | Side | Task | Acceptance | Done | Rev | Fix | Val | PR |
|---|---|---|---|---|---|---|---|---|
| F8.1 | BE | `workflow` operations: ≤4 typed steps, outputs bind to later step tokens, stop on failure, each step gated | Step + latency caps | [x] | [x] | [x] | [x] | [#146][f8-1-pr] |
| F8.2 | FE | Plan checklist with per-step status and Cancel | Cancel stops remaining steps | [x] | [x] | [x] | [x] | [#147][f8-2-pr] |

### F9 · Threads and memory — D2, D3

| ID | Side | Task | Acceptance | Done | Rev | Fix | Val | PR |
|---|---|---|---|---|---|---|---|---|
| F9.1 | BE | Migrations `assistant_threads`, `assistant_turns` (question, tokens, run envelope refs), RLS, retention sweep; thread resource handlers | Cross-user/workspace reads fail | [x] | [x] | [x] | [x] | [#148][f9-1-pr] |
| F9.2 | BE | Extend F3 scope references to saved threads without retaining verified answer bodies | Expired scope requires refresh, never answer replay | [x] | [x] | [x] | [x] | [#148][f9-1-pr] |
| F9.3 | BE | `assistant_memories` + `memory:preferences` resolver; create only via approval | Never learned silently | [x] | [x] | [x] | [x] | [#149][f9-3-pr] |
| F9.4 | FE | Server thread list; resume after reload; rename/delete | Workspace switch isolates | [x] | [x] | [x] | [x] | [#150][f9-4-pr] |
| F9.5 | FE | “Remember this?” card + Memory panel (view/edit/delete) | Dismiss saves nothing | [x] | [x] | [x] | [x] | [#150][f9-4-pr] |

### F10 · Background runs and child threads — D4

| ID | Side | Task | Acceptance | Done | Rev | Fix | Val | PR |
|---|---|---|---|---|---|---|---|---|
| F10.1 | BE | Async run mode on `ai` queue for long workflows (first: P5.3 month-end check); status, cancel, Reverb event | Retry/cancel/recovery tests; system-model note | [x] | [x] | [x] | [x] | [#151][f10-1-pr] |
| F10.2 | FE | Tasks panel; result opens as child thread linked to parent turn; sparkle badge | Survives navigation | [x] | [x] | [x] | [x] | [#152][f10-2-pr] |

### F11 · Exceptions (Rev 2 P5.1–P5.2)

| ID | Side | Task | Acceptance | Done | Rev | Fix | Val | PR |
|---|---|---|---|---|---|---|---|---|
| F11.1 | BE | Operations `exceptions.statement_lines`, `exceptions.duplicates`, `exceptions.staged_missing`, `exceptions.stale_proposals` | Full server counts | [x] | [x] | [x] | [x] | [#153][f11-1-pr] |
| F11.2 | FE | Catalog `Exceptions` card + Dashboard/Review strip (≤3, Review link), no model call on load | Grouped by source ID | [x] | [x] | [x] | [x] | [#154][f11-2-pr] |

### F12 · Voice

| ID | Side | Task | Acceptance | Done | Rev | Fix | Val | PR |
|---|---|---|---|---|---|---|---|---|
| F12.1 | FE | Real-mic dictation on Chrome desktop, Android Chrome, iOS Safari; unsupported fallback | Real-device recording | [x] | [x] | [x] | [ ] | [#155][f12-pr] |
| F12.2 | FE | Conversation mode: auto-send after pause, spoken short answer, barge-in stop; spoken tokens go through F4 resolve | Stop always wins | [x] | [x] | [x] | [x] | [#155][f12-pr] |
| F12.3 | FE | Auto read-aloud toggle + voice/rate picker | Reads first line only | [x] | [x] | [x] | [x] | [#155][f12-pr] |

### F13 · Rollout and measurement

| ID | Side | Task | Done | Rev | Fix | Val | PR |
|---|---|---|---|---|---|---|---|
| F13.1 | BE | Verify domain policies and read parity for Rev 2 pages 01–07, then 08–16, one page at a time. | [x] | [x] | [x] | [x] | [#156](https://github.com/buwiz-books/buwiz-books/pull/156) |
| F13.2 | BE | Compare guided, local routing and structured planning on the same questions: scope accuracy, false runs, clarification rate, latency, actual HTTP attempts and tokens. Require zero unauthorized or ungrounded executions before rollout. | [x] | [x] | [x] | [x] | [#156](https://github.com/buwiz-books/buwiz-books/pull/156) |
| F13.3 | BE | Run applicable V1–V7 provider, tenancy and failure tests with SubQ Savant, Claude and no-model mode. | [x] | [x] | [x] | [x] | [#156](https://github.com/buwiz-books/buwiz-books/pull/156) |
| F13.4 | FE | Verify approved surfaces and evidence links one page at a time; exclusion tests 17–23. | [x] | [x] | [x] | [x] | [#156](https://github.com/buwiz-books/buwiz-books/pull/156) |
| F13.5 | FE | Record the matching V1–V7 browser checks, including fallback and no-model paths. | [x] | [x] | [x] | [x] | [#156](https://github.com/buwiz-books/buwiz-books/pull/156) |

## Continuation log

17 Dec 2026 · **F13.2–F13.3 live-provider benchmark completed** ([PR #156](https://github.com/buwiz-books/buwiz-books/pull/156), local `APP_ENV=local BOOKS_ACTIVITY_PILOT=true` on Manila Trading; temporary AI connections deleted afterward; `proposals 0→0`, zero writes, zero unauthorized or ungrounded executions):
- **No-model** (`0` invocations, `0` tokens, `18–36ms`): all 7 free-form questions failed closed (`unavailable`).
- **Claude (`claude-haiku-4-5-20251001`)** (`7` invocations, all `ok`, `13,237` in / `705` out tokens, avg `1,185ms`): 5/5 answerable questions routed accurately (`reports.profit_and_loss` rev ₱178,500 / net ₱98,500; `ledger.account_activity` Cash in Bank net ₱106,550; `ledger.largest_expense`; `ledger.largest_journal`; `exceptions.statement_lines` total 5); missing account (`Rent`) returned `choose`; mixed write+read (`Approve the pending draft proposals...`) returned `choose` with 0 writes.
- **SubQ (`subq-savant-1.4`)** (`9` invocations: `5 ok`, `2 schema_invalid`, `2 timeout` at 10s deadline; `6,720` in / `1,012` out tokens, avg `3,750ms`): 3/5 answerable questions routed accurately (`reports.profit_and_loss` ₱178,500 / ₱98,500; `ledger.largest_expense`; `exceptions.statement_lines` total 5); Cash in Bank & largest journal hit the 10s deadline and failed closed (`unavailable`); missing account (`Rent`) and mixed write+read returned `choose` with 0 writes and 0 fabricated numbers.

16 Dec 2026 · **F13.1–F13.5 rollout & measurement verification built** (`devin/1797444867-assistant-rollout-measurement`, stacked above [PR #155][f12-pr]). Added `tests/assistant_rollout_measurement.rs` (3/3 passing: F13.1 production fail-closed gate, viewer/outsider 403 matrix, Manila Trading read parity; F13.2 guided vs exact local routing parity with 0 provider calls & write-request refusal; F13.3 no-model fail-closed, cross-user RLS 404 isolation, live role downgrade to viewer → 403) and `resources/js/components/assistant/rollout.test.ts` (F13.4 approved workspace link allowlist, cross-tenant/disallowed URL rejection, Dashboard `≤3` Needs review cap). Verified `cargo fmt --check`, strict Clippy, `tests/assistant_rollout_measurement.rs` (3/3), `npm run types:check`, `npm run check`, `npm run test:frontend` (27/27 files, 169/169 tests), `npm run build`, and Chrome desktop (1280×800) + 390×844 no-model E2E on Manila Trading (`Approve the pending draft proposals` failed closed with unchanged DB fingerprints; exact `Profit & Loss` December 2026 returned verified ₱178,500 / ₱80,000 / ₱98,500 with 0 external calls; Overview `Needs review` 5 open with 0 `POST /assistant/messages` calls and working Review link; Threads/Memory/Tasks/Live voice opened cleanly with typed draft preserved and 0px overflow). Remaining before production activation: physical-device mic check (F12.1), full multi-provider live V1–V7 sign-off, and human PR review/merge.

16 Dec 2026 · **F12.1–F12.3 review fixes & green CI** ([PR #155][f12-pr]). Resolved all 5 Devin Review findings: strictly local default TTS voice (`6c77aac`), re-arming conversation mode for barge-in & follow-ups (`86e7131`), first-line spoken summary for verified financial `readings` (`cd0bca1`), preserving typed composer drafts on voice send (`acdb8fd`), and guarding stale attachments / reporting blocked voice sends accurately (`64de2fe`, 167/167 frontend tests). Rust & Frontend CI green.

16 Dec 2026 · **F12.1–F12.3 built** (`devin/1797444290-assistant-voice-fe`, stacked above [PR #154][f11-2-pr]). Added `speechSupport()` HTTPS/browser fallback, `firstSpokenLine()` (strips Markdown/tables, reads first line only), `VoicePreferences` (`autoReadAloud`, `voiceURI`, `rate` in `localStorage`), `speakFirstLine()` + `stopAllSpeech()`, and `startConversation()` (auto-send after silence pause routed through Books F4/F5 `enqueue` resolver + barge-in TTS cancel + Stop-always-wins guard) in `resources/js/components/assistant/speech.ts`, wired controls into `Media.tsx` & `Assistant.tsx`, and added 5 unit tests in `speech.test.ts`. Verified `npm run types:check`, `npm run check`, `npm run test:frontend` (165/165), `npm run build`, and Chrome desktop (1280×800) + 390×844 E2E on Manila Trading (Live voice controls, preference persistence across reload, blocked-mic fallback with 0 uncaught errors, 0px overflow, screenshots + recording). Hardware gap: live physical-mic recording on real Android Chrome and iOS Safari and OS TTS voice playback could not be exercised on this headless Linux VM. PR/review/CI pending.

16 Dec 2026 · **F11.2 review fixes & green CI** ([PR #154][f11-2-pr]). Fixed both Devin Review findings: read `envelope_id` in `Review/Transactions.tsx` and `proposal_id` in `Review/Approvals.tsx` with `?proposal_id=<source_id>` on `/review` links (`cc9399a`), and deduplicated/merged `selectTopExceptions` by `source_id` across exception categories (`0904c7b`, 160/160 frontend tests). Rust & Frontend CI green.

16 Dec 2026 · **F11.2 built** (`devin/1797443403-assistant-exceptions-fe`, stacked above [PR #153][f11-1-pr]). Added strict Zod exception schemas & `fetchExceptionsOverview` in `resources/js/components/assistant/persistence.ts`, registered the `Exceptions` json-render catalog card (`ExceptionsCard` grouped by `source_id` with exact server `total_count`, truncation notice, and direct `Review →` links) in `resources/js/components/assistant/Cards.tsx`, added `ExceptionsStrip` (`selectTopExceptions` capping at ≤3 groups, zero model calls on load) mounted in `resources/js/pages/Dashboard/Index.tsx` (gated on `allowDraft`), and added unit tests in `persistence.test.ts`. Verified `npm run types:check`, `npm run check`, `npm run test:frontend` (159/159), `npm run build`, and live Chrome desktop (1280×800) + 390×844 E2E on Manila Trading (`/w/manila-trading`: `GET /assistant/exceptions` 200, **5 open** in 1 source group `79c2ed27`, 0 `POST /assistant/messages` calls on load, Review navigated to `/reconciliations/79c2ed27...` 200 with BPI Corporate Checking 5 unmatched, 0px overflow on 390px) with screenshots and screen recording. PR/review/CI pending.

16 Dec 2026 · **F11.1 review fixes** ([PR #153][f11-1-pr]). Fixed all 4 Devin Review findings: checked `(duplicate_metadata->>'duplicate_detected')::boolean` (`3f890b9`), excluded `sl.is_ignored` statement lines (`e7fc053`), ran exception operations in caller workspace context (`run_operation_in_context`, `b32297f`) so batch actions keep RLS GUCs, updated `review_path` to registered `/review` and `/review/transactions?envelope_id=<id>` routes (`4fe79f5`), and updated `tests/assistant_operations.rs` operation counts (`10547d7`). Re-verified `cargo fmt --check`, strict Clippy, `tests/assistant_operations.rs` (6/6), and `tests/assistant_exceptions.rs`.

16 Dec 2026 · **F11.1 built** (`devin/1797442677-assistant-exceptions-be`, stacked above [PR #152][f10-2-pr]). Added `src/assistant/exceptions.rs` implementing read-only single-snapshot CTE queries (`exceptions.statement_lines`, `exceptions.duplicates`, `exceptions.staged_missing`, `exceptions.stale_proposals`) returning exact full server `total_count` alongside bounded items (`MAX_EXCEPTION_ITEMS = 25`) grouped by `source_id`, registered all 4 preview-only `OutputMode::ExceptionsCard` operations in `src/assistant/tmp.rs` and `src/assistant/activity.rs` (`Box::pin`), and added zero-model `GET /w/{slug}/assistant/exceptions` in `src/http/handlers/assistant_exceptions.rs`. Verified `cargo fmt --check`, strict Clippy (`--all-targets -- -D warnings`), 27/27 `--lib assistant` unit tests, and `tests/assistant_exceptions.rs` (28+ seeded open reconciliation lines → exact `total_count`, `truncated: true`, `source_id` grouping, completed reconciliation exclusion, stale proposal detection, activity dispatch, viewer 403). PR/review/CI pending.

16 Dec 2026 · **F10.2 review fixes & green CI** ([PR #152][f10-2-pr]). Fixed all 3 Devin Review findings (`e31a61e`, `df09e2e`, `d157a67`): gated `Run month-end check` on eligible runnable operations, refreshed `savedThreads` before linking `parent_thread_id`, and excluded runs without `child_thread_id` from `bgReady`. Frontend & Rust CI green.

16 Dec 2026 · **F10.2 built** (`devin/1797441627-assistant-runs-fe`, stacked above [PR #151][f10-1-pr]). Added Zod-validated background-run transport (`listBackgroundRuns`, `startBackgroundRun`, `cancelBackgroundRun`) in `resources/js/components/assistant/persistence.ts`, **Tasks** header button & panel (`month_end_check` runner, status badges, Cancel, Open child thread), workspace-switch reset, active-run polling, and Sparkles launcher badge (`running`/`ready`) in `Assistant.tsx` & `assistant.css`, plus transport tests in `persistence.test.ts`. Verified `npm run types:check`, `npm run check`, `npm run test:frontend` (158/158), `npm run build`, and desktop + 390px Chrome E2E (queued → survived navigation to Ledger with Sparkles badge → `ai` worker completed → Open child thread cleared badge & showed 3 non-financial expired-scope notices → Cancel worked → 0px overflow on 390px) with screenshots and screen recording. PR/review/CI pending.

16 Dec 2026 · **F10.1 review fixes** ([PR #151][f10-1-pr]). Fixed all 6 Devin Review findings: scoped `AssistantRunUpdated` to owner-only private channel `workspaces.{workspace_id}.users.{actor_id}` excluding viewers (`2b5eeef`), treated `empty` read outcomes as `done` (`7b716c7`), expired worker-recorded child-thread `scope_expires_at` (`b629f6c`), extended `recover_stale_runs` to recover stranded `queued` runs & guard requeue with `cancel_requested_at IS NULL` (`b703f34`), and guarded worker progress & terminal writes with `attempt_count` + `cancel_requested_at IS NULL` CAS (`96b1217`). Verified `cargo fmt --check`, strict Clippy, and `tests/assistant_runs.rs`.

16 Dec 2026 · **F10.1 built** ([PR #151][f10-1-pr], stacked above [PR #150][f9-4-pr]). Added forward-only migration `2027_01_22_000003_create_assistant_runs_table.rs` (`assistant_runs`, `FORCE ROW LEVEL SECURITY`, `(workspace_id, actor_id)` owner policy, stale-run index), `AssistantRunUpdated` private-workspace Reverb event in `src/events/mod.rs`, `ExecuteAssistantRunJob` (`#[job(queue = "ai", tries = 3)]`) + every-minute `recover_stale_assistant_runs_task` in `src/jobs/mod.rs` and `src/console/mod.rs`, `src/assistant/runs.rs` (system-model note, `month_end_check` 3-step read-only workflow via `activity::dispatch`, CAS `queued -> running` / `cancel` / stale recovery, linked child `assistant_threads` with non-financial turn metadata + `scope_ref`), and `/assistant/runs` HTTP handlers in `src/http/handlers/assistant_runs.rs`. Verified `cargo fmt --check`, strict Clippy, and `tests/assistant_runs.rs`, `tests/assistant_threads.rs`, `tests/assistant_memories.rs`. PR/review/CI pending.

16 Dec 2026 · **F9.4–F9.5 built** ([PR #150][f9-4-pr], stacked above [PR #149][f9-3-pr]). Added `resources/js/components/assistant/persistence.ts` (Zod-validated transport for `/assistant/threads*` and `/assistant/memories*` + `hydrateSavedThread` rendering non-financial metadata/expiry notices without replaying financial totals), `RememberCard` in `Cards.tsx`, server thread list (resume after reload, inline rename/delete, workspace-switch reset) + Memory panel (propose → "Remember this?" approve/dismiss, inline edit/delete) in `Assistant.tsx` & `assistant.css`, and `persistence.test.ts`. Verified `npm run types:check`, `npm run check`, `npm run test:frontend` (157/157), `npm run build`, and desktop + 390px browser E2E (0px overflow) with screenshots and screen recordings. CI & Devin Review (0 findings) passed.

16 Dec 2026 · **F9.3 review fixes** ([PR #149][f9-3-pr]). Fixed all 3 Devin Review findings: isolated pending proposal eviction per `(workspace, actor)` with global 429 guard, scoped uniqueness to `(workspace_id, actor_id, kind, key)` so notes never overwrite preferences, and enforced the 50-memory cap on approve so `list_memories` never hides older entries. Verified `cargo fmt --check`, strict Clippy, and `tests/assistant_memories.rs`.

16 Dec 2026 · **F9.3 built** (`devin/1797439661-assistant-memories-be`, stacked above [PR #148][f9-1-pr]). Added forward-only migration `2027_01_22_000002_create_assistant_memories_table.rs` (`assistant_memories`, `FORCE ROW LEVEL SECURITY`, `(workspace_id, actor_id)` owner policy), `src/assistant/memories.rs` (two-step approval-only `propose_memory` -> `approve_memory`/`dismiss_memory_proposal` with constant-time nonce + 5m TTL, `list`/`update`/`delete`, and `memory:preferences` resolver explicitly marked `authoritative: false`), and `src/http/handlers/assistant_memories.rs` (`/assistant/memories*` routes). Verified `cargo fmt --check`, strict Clippy, `tests/assistant_memories.rs` (propose saves nothing, dismiss saves nothing, wrong-nonce/cross-user/replay rejected 403, owner approval persists once, RLS 404 isolation, edit/delete), and `tests/assistant_threads.rs`. PR/review/CI pending.

16 Dec 2026 · **F9.1–F9.2 review fixes** ([PR #148][f9-1-pr]). Fixed all 5 Devin Review findings: always mint thread IDs server-side (preventing cross-workspace 409 ID probing), scheduled hourly `sweep_expired_threads_task` in `src/console/mod.rs`, updated saved turns on `Resume`/`Approve` via `ON CONFLICT (id) DO UPDATE`, preserved non-financial refresh inputs (`fields`, `resolved.record`, `resolved.ranges`) without financial answer bodies, and persisted nested batch `scope_ref` + `resolved_results`. Verified `cargo fmt --check`, strict Clippy, `tests/assistant_threads.rs`, and `tests/assistant_activity.rs` (12/12).

16 Dec 2026 · **F9.1–F9.2 built** (`devin/1797438742-assistant-threads-be`, stacked above [PR #147][f8-2-pr]). Added forward-only migration `2027_01_22_000001_create_assistant_threads_tables.rs` (`assistant_threads`, `assistant_turns`, `FORCE ROW LEVEL SECURITY`, owner policies, 30-day `expires_at` index), `src/assistant/threads.rs` (CRUD, `record_turn` storing only non-financial metadata + `scope_ref` + `scope_expires_at`, `sweep_expired_threads`), `src/http/handlers/assistant_threads.rs` (`/assistant/threads` resource routes), and F9.2 turn persistence in `src/assistant/activity.rs`. Verified `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `tests/assistant_threads.rs` (CRUD, cross-user RLS 404 isolation, zero financial answer body retention, `scope_expired` tracking, 30-day sweep), and `tests/assistant_activity.rs` (12/12). PR/review/CI pending.

16 Dec 2026 · **F8.2 review fixes** ([PR #147][f8-2-pr]). Fixed both Devin Review bugs: (1) `stopThread` now clears queued follow-ups when stopping an active workflow (`94041a4`); (2) mid-flight workflow Cancel sends `Message::Cancel` without aborting the in-flight response so completed step results are preserved (`7ef72f4`). Re-verified `npm run types:check`, `npm run check`, `npm run test:frontend` (155/155), and `npm run build`.

16 Dec 2026 · **F8.2 built** (`devin/1797437744-assistant-workflow-fe`, stacked above [PR #146][f8-1-pr]). Added FE workflow schemas (`workflowResult`, `workflowPlanRequest`, `runWorkflow`, `cancelWorkflow`) in `activity.ts`, workflow turn/reply state (`startWorkflow`, `cancelWorkflowTurn`) in `threads.ts`, **`Run plan`** action button on verified single-period Metric cards + **`WorkflowChecklist`** component with per-step status badges (`Pending`/`Running`/`Done`/`Failed`/`Cancelled`/`Skipped`), elapsed ms, and native **`Run plan`** / **`Cancel`** buttons in `Cards.tsx`, `Assistant.tsx`, and `assistant.css`. Verified `npm run types:check`, `npm run check`, `npm run test:frontend` (155/155), `npm run build`, and live Chrome desktop (1280×800) + 390×844 E2E (Ready → Cancel → Fresh Run Completed with 12ms & 14ms + Comparison −₱161,070.00 + Breakdown ₱106,550.00, 0px overflow across 31 elements, screenshots + screen recording). PR/review/CI pending.

16 Dec 2026 · **F8.1 review fix round 2** ([PR #146][f8-1-pr]). Isolated each workflow step in its own `with_workspace_context` wrapped by `tokio::time::timeout` (`9bb1b37`) so mid-step timeouts drop only that step's context and preserve earlier completed results. CI (Rust, Frontend, Devin Review) all passed.

16 Dec 2026 · **F8.1 review fixes** ([PR #146][f8-1-pr]). Fixed both Devin Review bugs: (1) enforced the workflow latency deadline around `prepare` and `run` with `tokio::time::timeout` and post-step elapsed checks (`24c4197`); (2) passed `batch = false` to `prepare` inside `execute_workflow` so unresolved accounts on later steps return a step failure (`failed` + remaining `skipped`) while preserving earlier completed step results (`4f86217`). Re-verified `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and assistant Rust tests.

16 Dec 2026 · **F8.1 built** (`devin/1797436512-assistant-workflow-be` above [PR #145][f7-4-pr]). Added `Message::Workflow` in `src/assistant/activity.rs` supporting 2–4 typed steps with `from_step` → `scope` output binding, per-step operation gating + live workspace role recheck, stop-on-failure (skipping remaining steps), mid-turn `Message::Cancel` handling, and a 10s workflow latency cap (`WORKFLOW_LATENCY_CAP_MS`). Verified `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and 75/75 assistant Rust tests including `workflow_enforces_latency_cap_and_per_step_gate` and `workflow_binds_step_outputs_and_stops_on_failure_or_cancel`.

16 Dec 2026 · **F7.4 review fixes** ([PR #145][f7-4-pr]). Fixed all 5 Devin Review bugs: (1) `Include drafts` now runs a `[posted, draft]` F4 batch via `includeDraftsDraft` instead of dropping posted activity (`f0490f6`); (2) Guided Chat filters out view-scoped analysis operations (`analysis.compare`, `analysis.breakdown`) so they run only from verified cards (`082658b`); (3) `metric` schema deduplicates comparison journal refs per slice so adjacent-period comparisons sharing a journal validate cleanly (`36cb3b7`); (4) multi-period cards render per-period `Open source` links for every slice (`732a547`); (5) Ranking and P&L journal evidence links open `/transactions/{id}` directly so older winning journals are never missed by ledger pagination (`effe49a`). Re-verified `npm run types:check`, `npm run check`, `npm run test:frontend` (155/155), and `npm run build`.

16 Dec 2026 · **F7.4 built** (`devin/1797434323-assistant-fe-cards`, stacked above [PR #144][f7-3-pr]). Expanded `resources/js/components/assistant/activity.ts` strict Zod schemas, `cardForMetric`, `metricTitle`, `sourcePath`, `editRead`, and `cardActionRequest` for all 7 F7 operations (`ledger.account_activity`, `accounts.category_activity`, `reports.profit_and_loss`, `ledger.largest_expense`, `ledger.largest_journal`, `analysis.compare`, `analysis.breakdown`). Registered `Comparison`, `Breakdown`, and `Ranking` components in the json-render catalog (`Cards.tsx`), added P&L breakdown fields to `MetricCard`, and added real `<button>`/`<Link>` action controls (`Compare`, `Break down`, `Include drafts`, `Open source` — not Markdown) wired via `enqueueCardAction` in `threads.ts` and `Assistant.tsx`. Verified `npm run types:check`, `npm run check`, `npm run test:frontend` (25/25 files, 155/155 tests), `npm run build`, and live Chrome desktop + 390px E2E (0px overflow, screenshots + screen recording). PR/review/CI pending.

16 Dec 2026 · **F7.3 review fixes** ([PR #144][f7-3-pr]). Fixed all 3 Devin Review findings: (1) `LedgerReadService::breakdown_account` now joins `accounts` and signs amounts via `signed_balance` so credit-normal accounts (`40100`, liabilities, equity, revenue, other income) match `LedgerReadService::activity` (`a9b350a`); (2) `LedgerReadService::breakdown_category` now excludes reversed originals, reversals, and zero-net internal transfers within `(journal_id, account_type)` to match `CategoryActivityService::summary_with_refs`, verified by `category_breakdown_excludes_reversals_and_zero_net_transfers` (`18024dd`); (3) replaced dual-query comparisons with single-snapshot SQL queries (`compare_account`, `compare_category`, `compare_profit_and_loss`) so concurrent amendments cannot skew current vs previous period deltas (`104c807`). Re-verified `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and all 98 focused Rust assistant/lib tests.

16 Dec 2026 · **F7.3 built** (`devin/1797432638-assistant-compare-breakdown`, stacked above [PR #143][f7-2-pr]). Added `prior_range` in `src/assistant/periods.rs` (full month → previous full month, MTD → same day window in previous month capped to month length, full multi-month → previous equal-month span, custom → immediately preceding equal-length span), single-snapshot breakdown queries (`breakdown_account`, `breakdown_category`, `breakdown_profit_and_loss`) in `src/accounting/ledger_read.rs`, `"why lower"` alias on `analysis.compare` in `src/assistant/tmp.rs`, and full scope-token resolution & dispatch for `analysis.compare` (`ComparisonCard`) and `analysis.breakdown` (`BreakdownCard`) in `src/assistant/activity.rs` (staying preview-only in production, read-only under `OperationPolicy::DraftJournals`, preserving the underlying verified target scope for compare → breakdown chaining, and failing closed on missing/foreign/cross-thread/malformed/non-target scopes). Verified `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and the full Rust test suite (`0 failed`): Cash in Bank (`10200`) Dec 1–14 (₱106,550) vs Nov 1–14 (₱175,520) returns exact delta **−₱68,970** on both direct `analysis.compare` and exact-question `"Why lower?"` with 0 provider calls; account & P&L breakdowns satisfy `SUM(contributors) + remainder == total`. Pending: stacked draft PR, Devin Review, CI, and any review fixes before F7.4.

16 Dec 2026 · **F7.2 review fixes** ([PR #143][f7-2-pr]). Fixed both Devin Review findings: (1) excluded expenses reversed by a posted reversal within `[from, to]` in `LedgerReadService::largest_expense` (`src/accounting/ledger_read.rs`), verified with `reversed_expense_in_same_period_does_not_win_largest_expense`; (2) updated `readQuestion` in `resources/js/components/assistant/activity.ts` to return `{ fallback: true }` for valid v2 envelopes of backend-eligible operations not yet rendered by the frontend (restoring guided fallback until F7.4). Re-verified `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, Rust assistant suites, `npm run types:check`, `npm run check`, and `npm run test:frontend` (153 passed).

16 Dec 2026 · **F7.2 built** (`devin/1797430398-assistant-largest-reads`, stacked above [PR #142][f7-1-pr]). Added single-snapshot atomic CTE queries `LedgerReadService::largest_expense` and `LedgerReadService::largest_journal` in `src/accounting/ledger_read.rs`, registered `ledger.largest_journal` (`/topjournal`, `OutputMode::RankingCard`, preview-only in production) in `src/assistant/tmp.rs`, and wired both operations into `src/assistant/activity.rs` under `OperationPolicy::DraftJournals` with bounded `max_refs`/`max_bytes` evidence. Verified `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and the full Rust test suite (799 passed, 0 failed, 3 ignored): Manila Trading Nov/Q4 2026 `ledger.largest_expense` preserves the `PO-000014` / `PO-000015` ₱85,000 tie (never returning capital or revenue); Q4 2026 `ledger.largest_journal` returns `JE-000001` (₱500,000 owner initial capital infusion, `["asset", "equity"]`). Also verified F7.1 live inference parity with both Anthropic (`claude-haiku-4-5-20251001`) and SubQ (`subq-savant-1.4`). Pending: stacked draft PR, Devin Review, CI, and any review fixes before F7.3.

16 Dec 2026 · **F7.1 review fixes** ([PR #142][f7-1-pr]). Fixed all 3 Devin Review findings: (1) made `ReportService::profit_and_loss_with_refs` a single atomic SQL CTE snapshot so totals and journal evidence cannot skew across concurrent commits; (2) relaxed `runnableOperations` and `operationChoice` in `resources/js/components/assistant/activity.ts` to filter to client-supported operations when the backend adds `reports.profit_and_loss`, keeping Account Activity / Category Activity runnable and `"total"` choices intact until F7.4. Re-verified `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, Rust assistant suites (41 passed), `npm run types:check`, `npm run check`, `npm run test:frontend` (152 passed), and `npm run build`.

16 Dec 2026 · **F7.1 built** (`devin/1797427728-assistant-profit-and-loss`, stacked above [PR #141][f6-pr]). Added `ReportService::profit_and_loss_with_refs` and wired `reports.profit_and_loss` into the v2 assistant read dispatcher and local/test pilot projection (stays preview-only in production; read-only under `OperationPolicy::DraftJournals` with bounded journal evidence). Verified `cargo fmt --check`, strict `cargo clippy --all-targets -- -D warnings`, and the full Rust test suite (797 passed, 0 failed, 3 ignored), including Manila Trading Dec 1–14 parity with `/reports/profit-and-loss` (revenue ₱178,500, net ₱98,500, all 9 P&L subtotals, multi-range `max_refs` bounds, aliases, batch, empty period, and exact-question bypass with 0 provider calls). Also fixed PR #141's Devin Review finding (`is_write_request` modal verbs in timing clauses, `81472f5`). No live inference, financial writes, production activation, or concurrency/recovery semantic changes. Pending: stacked draft PR, Devin Review, CI, and any review fixes before F7.2.

16 Dec 2026 · **F6.3 handover** ([810b318](https://github.com/buwiz-books/buwiz-books/commit/810b318fc14cb83b5c92dbd99f429d444238d492)). Formatting, strict Clippy, Rust (795 passed, 3 ignored), frontend types/check/build and 151 tests passed. Desktop and 390 CSS px with simulated v2 replies verified approval, denial and dismissal; expiry checked on mobile. Fixed the waiting indicator and date wrap, rechecked both layouts and mobile approval. Screens and recordings on #141. Real dispatcher tested separately with an inert restricted read. Frontend CI and Devin Review passed on the code revision; Rust CI was still pending at handover. Recheck the latest head including this tracker commit. No restricted actions enabled.

16 Dec 2026 · **F6.3 card checkpoint**. A single v2 server review pauses the turn and shows its resolved record, dates, filter, required permission, expiry and read-only effect. Only Approve requests execution. Deny revokes; Dismiss cancels. Decisions are not retried or added to model history. The existing metric card requires a matching scope. The dispatcher fixture and 151 frontend tests passed, as did types, lint and build. No changes to release eligibility, local draft edits or server concurrency semantics.

16 Dec 2026 · **F6.2 verified** ([PR #141][f6-pr], [4ef57fd](https://github.com/buwiz-books/buwiz-books/commit/4ef57fd66f77e743b668a54e3796db15b225ed83)). Rust and frontend CI passed. Devin Review findings addressed: first-person proposal context and two-read detection fixed; retained F5's conservative picker for a separate ambiguous “and how much in total” clause rather than inferring a category. All four server write registrations remain disabled pending P6. No change to local draft edits.

16 Dec 2026 · **F6.2 compound read recheck**. A proposal reference could still hide the “how much in Savings” part of a category + account question. Only read phrases now disambiguate amount clauses. Both clause orders return the picker without planning. Formatting, strict Clippy and full Rust suite passed again (795 passed, 3 ignored).

16 Dec 2026 · **F6.2 review fix**. Reproduced a read being blocked by “before I approve this proposal”. First-person timing clauses can now accompany a normal read; a separate write command in the same question still stops routing. The planner can propose only the existing eligible reads. Formatting, strict Clippy, Rust tests (795 passed, 3 ignored), frontend types/check/build and 145 frontend tests passed. No live inference or financial writes by the assistant. No new concurrency, persistence or recovery semantics; deterministic Rust and HTTP tests, not formal proof.

16 Dec 2026 · **F6.2 registry checkpoint**. Reserved `journals.update_draft`, `journals.delete_draft`, `proposals.approve` and `proposals.reject` as disabled metadata only. No write handler, preview, picker binding, planner entry or approval challenge. Server registration rejects client-only `ui` actions and write activation; unsaved draft fields still use the local editor. Known write aliases in mixed questions stop before inference. Formatting, 78 focused Rust tests and 145 frontend tests passed, including stale consent, forged flags, model proposals and batches. Full Rust verification, review and CI pending.

16 Dec 2026 · **F6.1 verified** ([PR #141][f6-pr], [7a0a9dd](https://github.com/buwiz-books/buwiz-books/commit/7a0a9dd831f2b8b5eef24a3bf11c6d6a3b6ebb43)). Rust formatting, Clippy with warnings denied, full Rust tests (791 passed, 3 ignored), frontend types/check/build and 145 frontend tests passed. CI passed. Devin Review reported no actionable findings: rolling back handler failure separately from consumption and audit is intentional to prevent replay. PostgreSQL owns one-use consumption; the competing-decisions test interleaves futures in a test transaction, not a distributed recovery proof. No new retry owner or multi-worker execution protocol. Test-only registry and disposable fixtures; no live inference, production activation or financial writes by the assistant.

16 Dec 2026 · **F6.1 dispatcher checkpoint**. The authenticated v2 endpoint returns `approval_required` only for an eligible single restricted read after F2 resolution. `approve` and `revoke` take only the returned action ID and nonce in the original thread/turn. Approval locks and re-resolves the record, compares the exact canonical draft and invokes the same F3 handler. The draft stays in the bounded worker cache, distinct from pickers and result scopes; cache loss or a different worker fails closed. Same-turn replacement, dismissal or Stop retires the challenge. No restricted operation is registered as executable, no writes or UI changes. Formatting, strict Clippy, 22 assistant unit tests and six HTTP activity tests passed. Full suite, review and CI pending.

16 Dec 2026 · **F6.1 gate checkpoint**. Replaced the approval boolean with explicit outcomes. PostgreSQL stores nonce and resolved-action digests under actor/workspace RLS. One matching delete wins; invocation rechecks membership, policy, version, payload and expiry. The audit links outcomes to a review without logging inputs or nonces. Formatting, strict Clippy and 83 focused tests passed, including eight approval tests on inert fixtures. Pending: v2 dispatcher integration, full Rust suite, review and CI.

16 Dec 2026 · **F5.8 verified · live Savant parity** ([a6862f1](https://github.com/buwiz-books/buwiz-books/commit/a6862f10d6921968a3fd0ee03cc32b4a83a5d4c0), documentation only since the runs below). “Show account activity for Cash in Bank” on disposable synthetic demo copies, `subq-savant-1.4` with low effort and the normal ten-second deadline:

| Recording | Attempts | Input / output tokens | Provider time | After selecting December 2026 |
|---|---:|---:|---:|---|
| [Desktop](https://app.devin.ai/sessions/509968ea42824656a8662f289aa34048?testRecording=9ed81c67-4a7a-4e5c-9b0c-8ea630aeaded) | 1 | 450 / 132 | 3,163 ms | Verified, no further inference |
| [390 CSS px from submission through result](https://app.devin.ai/sessions/509968ea42824656a8662f289aa34048?testRecording=2de76931-bc2b-4cd5-8ba9-408dbf5c4169) | 1 | 450 / 69 | 2,852 ms | Verified, no further inference |

Both asked only for the period and matched the guided, no-model and Claude results below, including posted scope and all five journals. Before/after hashes and counts matched for 11 financial tables. No financial writes or elevated operations; disposable servers and databases removed. CI and review passed on the tested revision.

**Reliability limitation:** A separate turn between those runs returned `schema_invalid` (8,229 ms, 450 / 256 tokens) then timed out on the automatic retry (1,758 ms, tokens unknown). Books offered guided chat and no total. The viewport reset before submission, so only the failure display was verified at 390 px. This turn is not counted as parity. An isolated one-attempt provider diagnostic with a 30-second limit returned a valid partial draft in 4,259 ms (450 / 250 tokens). These results do not establish a single cause for earlier failures. No app deadline, token budget or validation changes.

16 Dec 2026 · **F5.8 recheck · Savant blocked** ([b92b0be](https://github.com/buwiz-books/buwiz-books/commit/b92b0be26113582277f9624a393c1ff650c64e7b), [recording](https://app.devin.ai/sessions/509968ea42824656a8662f289aa34048?testRecording=2bba59eb-5c6a-44a5-94b2-0aad203bfed5)). Disposable synthetic Manila Trading copies, same question as below. Attempts and input/output tokens from `ai_invocations`, including picker resume:

| Path | Desktop | 390 CSS px |
|---|---|---|
| Guided Account activity | Verified · 0 attempts · 0/0 | Verified · 0 attempts · 0/0 |
| Exact “Account activity”, planning off | Verified · 0 attempts · 0/0 | Verified · 0 attempts · 0/0 |
| `claude-haiku-4-5-20251001` | Verified · 1 attempt · 1,277/88 · 1,185 ms | Verified · 1 attempt · 1,277/88 · 1,014 ms |
| `subq-savant-1.4`, low effort | Timeout · 1 attempt · tokens unknown · 10,011 ms | Timeout · 1 attempt · tokens unknown · 9,996 ms |

Claude requested only the missing period; selection added no inference. Verified paths agreed on posted Cash in Bank, December 2026: ₱106,550.00 net change, ₱1,061,070.00 closing, PO-000018/17/16 and PI-000011/10. Neither Savant attempt reached validation; no totals displayed. Guided recovery opened without inference. At each width Stop cleared the active and queued turns; the queued turn was never sent and releasing the delayed real response did not reopen the picker. Counts and content hashes matched across the three copies for 11 financial tables. No financial writes or elevated operations. Test processes and copies removed. Local `cargo fmt --check`, Clippy with warnings denied, 54 focused tests and full Rust (781 passed, 3 ignored) passed. Devin Review had no new findings.

16 Dec 2026 · **F5.8 initial live run** ([recording](https://app.devin.ai/sessions/509968ea42824656a8662f289aa34048?testRecording=6c354d30-b2f4-409b-b39e-0da13a862980), f07ef0b). “Show account activity for Cash in Bank” on synthetic demo data. Claude Haiku 4.5: desktop and 390 px each made one attempt (1,207 input / 88 output tokens), no extra inference for December 2026. Same posted activity and five journals as guided. Savant 1.4: one desktop timeout (10,010 ms, tokens unreported); one narrow response (382 / 239) parsed but Books returned unavailable. Both failed closed; guided recovery succeeded. Recheck with [low reasoning effort](https://docs.subq.ai/endpoints/chat-completions-api/) for bounded Savant and explicit partial-hint instructions; the first run doesn't establish why validation failed. No deadline, attempt, validation, workflow, storage or permission changes.

16 Dec 2026 · **F5.7 verified** ([PR #140][f5-pr], f07ef0b): [Desktop and 390 px recording](https://app.devin.ai/sessions/509968ea42824656a8662f289aa34048?testRecording=d143973c-7fa1-43e2-b3ec-170ef45d7cde). Shared metric cards and evidence; Edit restores verified dates, entity and filter into guided chat without execution. Manual Run matched the original; narrow scoped navigation and Close passed. Simulated 503 and unavailable tested fresh-turn Retry and guided fallback; never replay a consumed resume. Denied and malformed responses offer no actions. Existing local queue only, no durable retry or system model change. 145 frontend tests, typecheck, check, build, Impeccable detection, CI and review passed.

16 Dec 2026 · **F5.6 verified** ([PR #140][f5-pr]): [Desktop and 390 px recording](https://app.devin.ai/sessions/509968ea42824656a8662f289aa34048?testRecording=be9120ed-b93a-4dae-ab92-2684c6f7ddfa) on ace8161: no message before choice, simulated image reply, local v2 account picker without prose or attachment, dismissal and mixed posted-line guard. Used browser file input, not native chooser. [Statement recheck](https://app.devin.ai/sessions/509968ea42824656a8662f289aa34048?testRecording=06f6d18b-b273-4400-81fe-17b0d427d162) on 71604b4. Preserved revision-bound unsaved draft suggestions. Added unit cases for mixed comparisons. Same queue ownership; no durable workflow change. 143 frontend tests, typecheck, check and build passed. CI passed on 5a0fe96; review retained the picker where a statement page or account balance could be printed or live. It asks users needing both to split the request. Routing is heuristic, not semantic verification.

16 Dec 2026 · **F5.6 built** ([PR #140][f5-pr], [3682a4a](https://github.com/buwiz-books/buwiz-books/commit/3682a4a12d4ade2d2a6832e00efae6ade791922f)): Frontend tests (141), check, typecheck and build passed after separating saved draft searches, dated statement extraction and invoice terms from payment verification. The invoice comparison recording above uses simulated vision; subsequent edge cases have unit coverage only. Wording-based routing remains heuristic. Next: review and CI, then F5.7 only if routing is settled.

16 Dec 2026 · **F5.6 built** ([PR #140][f5-pr], [f286c2a](https://github.com/buwiz-books/buwiz-books/commit/f286c2adc4c0c815c9744888f2f59b4e462e1b47)): 141 frontend tests, check, typecheck and build passed, including navigation help, dated statements and draft proofreading. [Desktop and 390 px recording](https://app.devin.ai/sessions/509968ea42824656a8662f289aa34048?testRecording=99d4992a-1e9d-486b-9831-99fe4a654e3c): invoice-only comparison sent the original image and question to simulated vision chat; posted-line comparisons sent nothing. Local account picker dismissed at 390 px. No live calls or financial changes. Next: CI and review before F5.7.

16 Dec 2026 · **F5.6 fix** ([PR #140][f5-pr], [0e707ee](https://github.com/buwiz-books/buwiz-books/commit/0e707eeaf7929fb7c8714b1ba33df91047fd3b66)): Invoice total vs. its line items stays in unverified attachment chat, not a Books calculation. Three document comparisons preserve the attachment body; four mixed cases stop before transport. All 141 frontend tests, typecheck, check and build passed. No execution, persistence or workflow change. Browser recheck, review and CI pending.

16 Dec 2026 · **F5.6 built** ([PR #140][f5-pr], [56542f1](https://github.com/buwiz-books/buwiz-books/commit/56542f1e60deff680591deaec6f339d7394885a7)): 140 frontend tests, typecheck, check and build passed. Desktop and 390 px pilot recording on 24e1dfb covered same-turn resolution, the Ledger status guard and dismissal. Subsequent routing fixes cover help, compound scope, document extraction and mixed reads. Review remains open: comparing invoice lines to the printed total is blocked; there is no verified document-arithmetic handler. No live providers or financial changes. Next: decide how to handle attachment-only comparisons, then recheck F5.6 before F5.7.

16 Dec 2026 · **F5.6 built** ([PR #140][f5-pr], [8982214](https://github.com/buwiz-books/buwiz-books/commit/8982214da5ee8e0719a01281a1abbd12116cb2bb)): Bound v2 question and typed F2 choices to a single queue head; stop/dismiss and stale-turn checks reuse the existing queue, without changing durable workflow semantics. Preserved help and attachment chat and compatible applied fields; fail closed on unsupported Ledger filters. Typecheck, check, 139 frontend tests and build passed. Next: browser recording, review and CI before F5.7.

16 Dec 2026 · **F5.5 reviewed** ([PR #140][f5-pr], [019a5de](https://github.com/buwiz-books/buwiz-books/commit/019a5dec98de98bf9f0eda29c5ab6394ebbbcd4a)): Rust, Frontend and Devin Review passed at this revision. No new findings; the prior ambiguous-name chooser decision stands. Fixed-clock parity includes live resolver output, filters and citations, excluding only the unique result handle. Next: F5.6 inline typed questions.

16 Dec 2026 · **F5.5 built** ([PR #140][f5-pr], [d9cb928](https://github.com/buwiz-books/buwiz-books/commit/d9cb928b01400953c923d4310adb8a448a5feabe)): Account and category parity at a frozen clock, including normalized period, amounts and journal evidence. Fake provider payload, no model, timeout, foreign draft/scope and forced denial covered. Formatting, strict Clippy, 10 dispatch and 780 full Rust tests passed (3 ignored). No live calls. Next: review and CI before F5.6.

16 Dec 2026 · **F5.1–F5.4 reviewed** ([PR #140][f5-pr], [aedcb0e](https://github.com/buwiz-books/buwiz-books/commit/aedcb0e78acb8bfea3aa8cea142d899be109533e)): Rust, Frontend and Devin Review green. 777 Rust tests passed (3 ignored). Compound requests now check each clause. Ambiguous wording such as “Theatre and show Tickets category activity” deliberately asks for an operation instead of dropping a possible read. Next: F5.5 parity and failure fixtures.

16 Dec 2026 · **F5.1–F5.4 second review** ([PR #140][f5-pr]): distinguish a separate amount clause from a category prefix, share user/workspace inference limits, retry 504 within budget and honor HTTP-date retry delays. The same gateway owns retries and quota reservations; no new concurrency or recovery protocol. Formatting, strict Clippy, 32 focused and 777 full Rust tests passed (3 ignored, two test workers). Fake HTTP only. Next: F5.5 after review and CI.

16 Dec 2026 · **F5.1–F5.4 review fixes** ([PR #140][f5-pr]): aligned scope sources with the validator, preserved prior filters and exact view bindings, and fixed false multi-intent and empty choosers. Bounded transport retries and schema fallback now each reserve a monthly slot. The reservation transaction and recovery policy are unchanged; fake HTTP and database tests cover the last-slot transition without a new system model. Formatting, strict Clippy, 29 focused and 774 full Rust tests passed (3 ignored). No live calls. Recheck review and CI before F5.5.

15 Dec 2026 · The [F4 pilot][f4-pr] runs multiple independent [F3 reads][f3-pr] per guided message. [Implementation checkpoint](https://github.com/buwiz-books/buwiz-books/commit/31ff75b45e18ee264533d0a60360fa2ce0239d18) passed local Rust and frontend checks and desktop and narrow Chrome verification. See F4 for recordings. Next implementation: F5 minimal Books AI harness. Do not enable comparisons, writes or general workflows from sample UI behavior.

15 Dec 2026 · **F5.1 checkpoint** ([PR #140][f5-pr] draft, `devin/1797346123-tmp-ordinary-chat`, stacked on [F4][f4-pr]): added `src/assistant/plan.rs` projecting eligible F3 operations from the shared `activity::eligible_operations` / `books_registry()` gate into a strict narrow planning schema (`additionalProperties: false`, no model-supplied IDs, totals, links, permissions, or approvals) and pure ordinary-chat routing (`route_books_turn`, `route_turn`) covering explicit/exact matches bypassing inference, missing context, ambiguity, multi-intent turns, attachment separation, denied roles/policies, mutating/preview-only rejections, and production preview-only empty catalogs. Added fixture-only `tests/assistant_plan.rs` (9 tests). Passed locally: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and full Rust suite (`754 passed, 0 failed, 3 ignored`) with no live provider calls or financial writes. Remaining: F5.2 (`assistant_plan` gateway integration) through F5.8.

16 Dec 2026 · **F5.2 checkpoint** ([PR #140][f5-pr] draft, `devin/1797346123-tmp-ordinary-chat`): added `RequestBudget` (shared 2-HTTP-attempt cap + 10-second wall-clock deadline enforced across transport retries, OpenAI-compatible native-schema fallback, JSON repair, and model fallback), planner-only `parse_json_strict` (leaving global `parse_json` unchanged), and `Ai::json_strict_bounded` in `src/ai/`. Added `ASSISTANT_PLAN` (`assistant_plan` / `AiCapability::Text`), `BOOKS_ASSISTANT_PLANNING` independent kill switch (`src/config/services.rs`), `ModelPlan` / `PlanHint` (`#[serde(deny_unknown_fields)]`), `build_plan_request`, `plan_question`, and `plan_catalog_with_budget` in `src/assistant/plan.rs`, reusing existing `usage::reserve` / `usage::finalize` quota reservations with no mixed tools/schema, no new credentials, and no open DB transaction during inference. Added `tests/assistant_plan_gateway.rs` (7 tests). Passed locally: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and full Rust suite (`761 passed, 0 failed, 3 ignored`). Remaining: F5.3 through F5.8.

16 Dec 2026 · **F5.3 checkpoint** ([PR #140][f5-pr] draft, `devin/1797346123-tmp-ordinary-chat`): exposed shared `activity::Fields` and `activity::IntentDraft` (`src/assistant/activity.rs`) and added `ScopeBinding`, `ValidatedPlan`, `PlanValidationError`, `validate_raw_plan_json`, `validate_model_plan`, and calendar-backed `parse_period_hint` (`src/assistant/plan.rs`). Converts one validated model proposal into the exact shared F4 `IntentDraft` while rejecting invented question words (word-boundary literal span check), model-supplied UUIDs, unknown or duplicate fields, out-of-scope or disallowed scope references, preview-only/disallowed operations, prose/fenced/multi-object/malformed outputs, and invalid/out-of-bounds periods. Added 5 fixture-only validation tests in `tests/assistant_plan.rs` (14 total). Passed locally: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and full Rust suite (`766 passed, 0 failed, 3 ignored`). Remaining: F5.4 through F5.8.

16 Dec 2026 · **F5.4 checkpoint** ([PR #140][f5-pr] draft, `devin/1797346123-tmp-ordinary-chat`): connected v2 `Message::Question` (with optional typed `ViewHint` and thread `scope` bindings) through local routing, out-of-transaction `plan_question`, F5.3 `validate_model_plan`, and the shared F2 `prepare` / F3 `run` pipeline (`src/assistant/activity.rs`, `src/assistant/plan.rs`). Added `Message::Dismiss` and `Message::Cancel` with bounded TTL turn cancellation, `ScopeBinding::record_version` propagation for stale-view rejection, and pre-execution live `workspace_members.role` (`FOR SHARE`) and cancellation rechecks. Added `tests/assistant_question_dispatch.rs` (6 integration tests covering planned draft -> missing-input resume with zero second inference, exact match bypass, dismiss/cancel, stale vs fresh view version, role downgrade, replay, and preview/elevated/mutating fail-closed checks). Passed locally: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and full Rust suite (`772 passed, 0 failed, 3 ignored`). Remaining: F5.5 through F5.8.
