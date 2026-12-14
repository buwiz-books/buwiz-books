# Books assistant extensions

`AssistantLayout` is the persistent Inertia layout for signed-in workspace members who can draft journals. It keeps threads in memory across page visits, not reloads. A different user, workspace or lost access unmounts the session and aborts pending browser requests. Only Island visibility is saved locally.

## Add a source

Use `useAssistantSource` in a mounted page (or in a persistent workspace component for a global source). Memoize the source with all values read by its actions and snapshots. Unmounting removes it. Built-in global navigation and workspace context live in `AssistantLayout`.

```tsx
import { useMemo } from 'react';
import { useAssistantSource, type AssistantSource } from '@/components/assistant/api';

const id = `invoice:${invoice.id}:total`;
useAssistantSource(useMemo<AssistantSource>(() => ({
    scope: 'page',
    commands: [{ label: 'Find invoice', run: () => search.current?.focus() }],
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
- Commands are client actions invoked by the user, not tools for the model. Avoid automatic mutations and preserve existing authorization.

## Message contract

`POST /w/{slug}/assistant/messages` accepts JSON with CSRF headers: `{question, context?, images?, history?}`. Each snapshot is `{kind, label, data}`. Each history entry is `{question, context, answer}`. The client reuses up to four successful text answers and their snapshots, never image bytes, across follow-ups in the same thread. Start a new thread to exclude prior context.

Limits: 4,000 question characters, 12 snapshots, 32 fields each, 24,576 serialized bytes per question with context, 16,384 bytes per prior answer, and four PNG/JPEG data URLs totaling at most 1,500,000 bytes. Limits apply per user (20/min) and workspace (60/min). Workspace AI settings choose text or vision. Success returns `{answer, model, invocation_id}`; provider failures return `{error}`. Authorization, request validation and rate limits use HTTP errors.

Stop cancels that thread’s browser request and queued questions. A provider may still complete and bill an already dispatched request. Voice transcription uses browser speech recognition with explicit start and transcript review; read-aloud requires an available local English voice.
