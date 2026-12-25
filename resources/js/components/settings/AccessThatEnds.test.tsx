import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import type { WebhookEndpointItem, WorkspaceApiTokenItem, WorkspaceInvitation } from '@/types/books';
import { EndingTokensAndWebhooks, accessThatEnds, endsAnything } from './AccessThatEnds';

const token = (name: string, created_by: string, revoked_at: string | null = null) =>
    ({ id: name, name, created_by, revoked_at }) as WorkspaceApiTokenItem;
const webhook = (url: string, created_by: string, is_active = true) =>
    ({ id: url, url, created_by, is_active }) as WebhookEndpointItem;
const invitation = (
    email: string,
    invited_by: string,
    role: WorkspaceInvitation['role'],
    status: WorkspaceInvitation['status'] = 'pending',
) => ({ id: email, email, invited_by, role, status }) as WorkspaceInvitation;

const ACCESS = {
    tokens: [token('Tax app', '7'), token('Old app', '7', '2026-01-01'), token('Other app', '8')],
    webhooks: [
        webhook('https://a.test', '7'),
        webhook('https://paused.test', '7', false),
        webhook('https://b.test', '8'),
    ],
    invitations: [
        invitation('owner@books.test', '7', 'owner'),
        invitation('viewer@books.test', '7', 'viewer'),
        invitation('joined@books.test', '7', 'viewer', 'accepted'),
        invitation('other@books.test', '8', 'owner'),
    ],
};

function ending(role: Parameters<typeof accessThatEnds>[1]) {
    const { tokens, webhooks, invitations } = accessThatEnds('7', role, ACCESS);
    return [tokens.map((item) => item.name), webhooks.map((item) => item.url), invitations.map((item) => item.email)];
}

describe('accessThatEnds', () => {
    it('ends all that works when the member may not manage the workspace any more', () => {
        const all = [['Tax app'], ['https://a.test'], ['owner@books.test', 'viewer@books.test']];
        expect(ending('accountant')).toEqual(all);
        expect(ending('viewer')).toEqual(all);
        expect(ending(null)).toEqual(all);
    });

    it('ends only invitations as an owner when an owner becomes an admin', () => {
        expect(ending('admin')).toEqual([[], [], ['owner@books.test']]);
        expect(ending('owner')).toEqual([[], [], []]);
    });

    it('ends nothing for a member who set nothing up', () => {
        expect(endsAnything(accessThatEnds('9', 'viewer', ACCESS))).toBe(false);
        expect(endsAnything(accessThatEnds('7', 'viewer', ACCESS))).toBe(true);
    });
});

describe('EndingTokensAndWebhooks', () => {
    it('names the tokens and webhooks', () => {
        const html = renderToStaticMarkup(<EndingTokensAndWebhooks {...accessThatEnds('7', 'viewer', ACCESS)} />);
        expect(html).toContain('stop working for good');
        expect(html).toContain('<strong>Tax app</strong>');
        expect(html).toContain('<strong>https://a.test</strong>');
    });
});
