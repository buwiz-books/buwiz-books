# Books assistant extensions

`AssistantLayout` is the persistent Inertia layout for signed-in workspace members who can draft journals. The assistant starts closed. Use the sparkle at the right end of the workspace navbar to toggle it, or ⌘/Ctrl K for commands. Closing keeps threads in memory across page visits, not reloads. A different user, workspace or lost access unmounts the session and aborts pending browser requests.

## Add a source

Use `useAssistantSource` in a mounted page (or in a persistent workspace component for a global source). Memoize the source with all values read by its actions and snapshots. Unmounting removes it. Built-in global navigation and workspace context live in `AssistantLayout`.

```tsx
import { useMemo } from 'react';
import { useAssistantSource, type AssistantSource } from '@/components/assistant/api';

const id = `invoice:${invoice.id}:total`;
useAssistantSource(useMemo<AssistantSource>(() => ({
    scope: 'page',
    commands: [{ access: 'read', label: 'Find invoice', run: () => search.current?.focus() }],
    items: [{
        id, kind: 'Invoice total', label: invoice.number,
        data: { total: invoice.total, currency: invoice.currency },
    }],
}), [id, invoice.number, invoice.total, invoice.currency]));

// On the matching visible element:
<span data-assistant={id}>{invoice.total}</span>
```

- Use `scope: 'global'` for workspace-wide actions or context. Scope labels commands; component lifetime controls availability.
- Use unique, namespaced keys tied to record identity, never a row index. The closest marked element wins on ⌘/Ctrl-click or touch selection. `@` browses registered items without requiring DOM markers.
- Include only explicitly shareable fields as strings. `id` and `hint` stay local. A changed or missing item blocks sending until refreshed, kept or removed. Submitted and queued turns are immutable snapshots.
- Commands are client actions invoked by the user, not tools for the model. Only `access: 'read'` runs immediately. Use `mutation` or `elevated` with a concrete `detail` describing the effect. The palette requires approval once, provided the same command is still registered. Approval never grants a role: check workspace permissions when registering privileged commands and enforce policy independently on the server.

## Message contract

This part is about chat messages. Activities use version 2 messages, see [Activities](#activities).

`POST /w/{slug}/assistant/messages` accepts JSON with CSRF headers: `{question, context?, images?, history?}`. Each snapshot is `{kind, label, data}`. Each history entry is `{question, context, answer}`. The client reuses up to four successful text answers and their snapshots, never image bytes, across follow-ups in the same thread. Start a new thread to exclude prior context.

Limits: 4,000 question characters, 12 snapshots, 32 fields each, 24,576 serialized bytes per question with context, 16,384 bytes per prior answer, and four PNG/JPEG data URLs totaling at most 1,500,000 bytes. Limits apply per user (20/min) and workspace (60/min). Workspace AI settings choose text or vision. Success returns `{answer, model, invocation_id}`; provider failures return `{error}`, and so does chat that is turned off in AI settings (`turned_off`). Authorization, request validation and rate limits use HTTP errors.

Stop cancels that thread’s browser request and queued questions. A provider may still complete and bill an already dispatched request. Voice transcription uses browser speech recognition starting on the mic tap, with review before sending. Live voice resumes after silence, pausing on repeated silence, tab hiding or errors. The browser may use a remote speech service; read-aloud requires an available local English voice.


## Replies and review

Render Markdown without HTML, remote images or arbitrary links. Only known Books pages and financial tabs resolve relative to the current workspace. The model may include one fenced `books` object, validated by the local catalog adapter. It cannot supply a render tree, bindings, handlers or routes. Invalid blocks remain inert text.

- `Financial` selects an attached snapshot by index. A lone ledger row is also shown alongside prose-only replies. Figures come from the selected data, not model output.
- `Choice` offers single or multiple selection plus free text. Send answer queues a follow-up without touching unrelated composer text or attachments. Dismiss is local. Neither is approval.
- `Approval` proposes replacing only an attached unsaved Description or Reference. The client compares the current draft revision and field against the submitted snapshot. Approval applies to the form only, not a save or post. Dismissal and approval survive collapsing and reopening the in-memory thread. A chat reply runs no tools.

## Activities

The same address also takes `{version: 2, thread, turn, message}`. The `kind` of the message is `question`, `operation`, `batch`, `workflow`, `resume`, `follow_up`, `dismiss`, `approve`, `revoke` or `cancel`. Books reads the figures itself with the operations of `src/assistant/tmp.rs`. A model may only choose an operation and its fields for a typed question, and the server checks that choice. It may also write the typed plan of a `codemode.query`, which looks at posted ledger lines and changes nothing.

- The answer has `result.kind`: `result`, `empty`, `choose`, `batch`, `workflow`, `approval_required`, `unavailable` (often with a `reason`) or `denied`.
- Scopes and half-filled drafts are rows in PostgreSQL. They live for five minutes, belong to one person and thread, and work once.
- A query of an activity stops after 10 seconds, and one of `codemode.query` after 3 seconds. The answer is then `unavailable` with the reason `too_slow`, the turn is saved, and the page asks for a shorter period.
- Turns are saved in the thread without their amounts. A run (`/assistant/runs`) does its steps in the background.
- A draft entry or a bank match starts as a preview. Saving it needs a press on the card, a fresh review that works once, and a receipt that the app cannot change. An amount with more decimals than the currency has is refused.

| Setting | Default | What it does |
| --- | --- | --- |
| `BOOKS_ASSISTANT_CHAT` | Open on a local machine, closed on a live server | `true` opens the chat and `false` closes it. While it is closed, these addresses under `/assistant` answer 404: `messages`, `threads`, `runs`, `memories`, `operations`, `tokens` and `draft-journal-*`. `exceptions` (the items to review on the overview) and `reconciliation-*` (the approval of a bank match) stay open. They never call a model. |
| `BOOKS_ACTIVITY_PILOT` | `false` | On a local machine, opens the activities that are not released yet. It does nothing on a live server. |
| `BOOKS_ASSISTANT_PLANNING` | `true` | Lets a model choose the operation for a typed question. |
| `BOOKS_ASSISTANT_DRAFT_WRITES` | `false` | Lets an approved preview save a draft or a bank match. Without it there are only previews. |

On a live server only activities that a person has reviewed and released can run.
