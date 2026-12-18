import { describe, expect, it } from 'vitest';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { hydrateSavedThread } from './persistence';
import { RememberCard } from './Cards';

describe('F9.4-F9.5 thread & memory persistence UI helpers', () => {
    it('hydrates saved threads with non-financial metadata and flags expired scopes', () => {
        const thread = hydrateSavedThread(7, {
            thread: {
                id: '11111111-1111-4111-8111-111111111111',
                title: 'December Cash Review',
                created_at: '2026-12-16T00:00:00Z',
                updated_at: '2026-12-16T00:05:00Z',
                expires_at: '2027-01-15T00:05:00Z',
            },
            turns: [
                {
                    id: '22222222-2222-4222-8222-222222222222',
                    invocation_id: null,
                    question: 'Cash in Bank December 2026',
                    operation: 'ledger.account_activity',
                    result_kind: 'result',
                    tokens: { fields: { account: '10200' } },
                    scope_ref: '33333333-3333-4333-8333-333333333333',
                    scope_expires_at: '2026-12-16T00:10:00Z',
                    scope_expired: true,
                    elapsed_ms: 14,
                    created_at: '2026-12-16T00:05:00Z',
                },
            ],
        });

        expect(thread.id).toBe(7);
        expect(thread.reference).toBe('11111111-1111-4111-8111-111111111111');
        expect(thread.customTitle).toBe('December Cash Review');
        expect(thread.messages).toHaveLength(1);
        expect(thread.messages[0].text).toContain('scope expired');
        expect(thread.messages[0].text).not.toContain('106,550');
    });

    it('renders the Remember this? card with Save memory and Dismiss actions', () => {
        const html = renderToStaticMarkup(
            createElement(RememberCard, {
                proposal: {
                    proposal_id: '44444444-4444-4444-8444-444444444444',
                    nonce: 'abc123',
                    key: 'reporting_period',
                    value: 'Prefer monthly PHP summaries',
                    kind: 'preference',
                    expires_in_secs: 300,
                },
                onApprove: () => {},
                onDismiss: () => {},
            }),
        );

        expect(html).toContain('Remember this?');
        expect(html).toContain('reporting_period');
        expect(html).toContain('Prefer monthly PHP summaries');
        expect(html).toContain('Save memory');
        expect(html).toContain('Dismiss');
        expect(html).toContain('never override verified Books numbers');
    });
});
