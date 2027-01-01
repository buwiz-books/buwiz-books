import type { ReactNode } from 'react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { mount } from '@/components/reconciliations/testMount';
import type { WebhookDeliveryItem, WebhookEndpointItem, WorkspaceApiTokenItem } from '@/types/books';
import WorkspaceSettings from './Settings';

const showToast = vi.hoisted(() => vi.fn());
const business = vi.hoisted(() => ({ is_practice: false }));

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({
    Head: 'title',
    Link: 'a',
    router: { reload: vi.fn() },
    usePage: () => ({
        props: {
            auth: { user: { id: 1, email_verified: true } },
            workspace: {
                slug: 'acme',
                role: 'owner',
                functional_currency: 'PHP',
                timezone: 'Asia/Manila',
                is_practice: business.is_practice,
            },
        },
    }),
    useForm: (data: object) => ({ data, setData: vi.fn(), errors: {}, processing: false }),
}));
vi.mock('@/layouts/AppLayout', () => ({ AppLayout: ({ children }: { children: ReactNode }) => children }));
vi.mock('@/components/settings/AiSettingsTab', () => ({
    AiSettingsTab: ({ noNewConnection }: { noNewConnection?: ReactNode }) => noNewConnection || 'Add connection',
}));
vi.mock('@/components/ui/Toast', () => ({ useToast: () => ({ showToast }) }));
vi.mock('@/components/ui/Modal', () => ({
    Modal: ({ open, children, footer }: { open: boolean; children: ReactNode; footer?: ReactNode }) =>
        open ? [children, footer] : null,
}));
vi.mock('@/components/ui/Combobox', () => ({ Combobox: () => null }));
vi.mock('@/components/ui/MultiCheckboxCombobox', () => ({ MultiCheckboxCombobox: () => null }));

const fetch = vi.fn();

beforeEach(() => vi.stubGlobal('fetch', fetch));
afterEach(() => {
    vi.unstubAllGlobals();
    vi.clearAllMocks();
});

const hook: WebhookEndpointItem = {
    id: 'hook',
    url: 'https://example.com/hook',
    events: ['journal.posted'],
    is_active: true,
    created_at: '2026-12-01T00:00:00Z',
};
const delivery: WebhookDeliveryItem = {
    id: 'sent',
    webhook_endpoint_id: 'hook',
    event_name: 'journal.posted',
    status: 'failed',
    attempt_count: 1,
    created_at: '2026-12-01T00:00:00Z',
};
const token: WorkspaceApiTokenItem = {
    id: 'token',
    name: 'Tax export',
    token_last4: '1234',
    scopes: ['tax:read'],
    created_at: '2026-12-01T00:00:00Z',
};

type Page = ReturnType<typeof mount>;

const actions: Array<[string, 'webhooks' | 'tokens', (page: Page) => void]> = [
    [
        'Could not create webhook endpoint',
        'webhooks',
        (page) => {
            page.click('Add Endpoint');
            page.change('webhook-url', 'https://example.com/other');
            page.click('Create Webhook');
        },
    ],
    ['Could not update webhook endpoint', 'webhooks', (page) => page.click('Pause')],
    [
        'Could not delete webhook endpoint',
        'webhooks',
        (page) => {
            const remove = page.find((props) => props['aria-label'] === `Delete webhook ${hook.url}`);
            (remove.onClick as () => void)();
            page.click('Delete Webhook');
        },
    ],
    ['Could not replay webhook delivery', 'webhooks', (page) => page.click('Replay')],
    ['Could not load webhook deliveries', 'webhooks', (page) => page.click('Deliveries')],
    [
        'Could not create API token',
        'tokens',
        (page) => {
            page.click('New API Token');
            page.change('api-token-name', 'Second');
            page.click('Generate Token');
        },
    ],
    [
        'Could not revoke API token',
        'tokens',
        (page) => {
            page.click('Revoke');
            page.click('Revoke Token');
        },
    ],
];

it.each(actions)("%s: shows the server's reason, or only this when there is none", async (general, tab, run) => {
    const shown = async () => {
        showToast.mockClear();
        const loads = general.includes('load');
        const page = mount(
            <WorkspaceSettings
                initialTab={tab}
                countryCodes={[]}
                webhooks={[hook]}
                apiTokens={[token]}
                initialWebhookDeliveries={loads ? {} : { hook: [delivery] }}
                initialExpandedWebhookId={loads ? null : 'hook'}
            />,
        );
        run(page);
        await vi.waitFor(() => expect(showToast).toHaveBeenCalled());
        return showToast.mock.lastCall?.[0];
    };
    fetch.mockResolvedValueOnce(Response.json({ message: 'Ask an owner' }, { status: 422 }));
    expect(await shown()).toBe('Ask an owner');
    fetch.mockResolvedValueOnce(Response.json({ message: 'Server Error' }, { status: 500 }));
    expect(await shown()).toBe(general);
    fetch.mockRejectedValueOnce(new TypeError('Failed to fetch'));
    expect(await shown()).toBe(general);
});

it.each([true, false])('a practice business says why no AI connection can be added: %s', (isPractice) => {
    business.is_practice = isPractice;
    const text = mount(<WorkspaceSettings initialTab="ai" countryCodes={[]} />).text();
    business.is_practice = false;
    expect(text.includes('Nothing goes out, so no AI connection can be added.')).toBe(isPractice);
    expect(text.includes('Add connection')).toBe(!isPractice);
});

it.each([
    ['webhooks', 'Add Endpoint', true],
    ['webhooks', 'Add Endpoint', false],
    ['tokens', 'New API Token', true],
    ['tokens', 'New API Token', false],
] as const)('a practice business says why it has no button: %s, %s, %s', (tab, button, isPractice) => {
    fetch.mockResolvedValueOnce(Response.json({ api_tokens: [] }));
    business.is_practice = isPractice;
    const text = mount(<WorkspaceSettings initialTab={tab} countryCodes={[]} />).text();
    business.is_practice = false;
    expect(text.includes('This business is only for practice. Nothing goes out.')).toBe(isPractice);
    expect(text.includes(button)).toBe(!isPractice);
    if (tab !== 'tokens') return;
    expect(text).toContain('No workspace API tokens created yet.');
    expect(text.includes('token to connect')).toBe(!isPractice);
});

it.each([true, false])('a practice business says why nobody can be invited: %s', (isPractice) => {
    business.is_practice = isPractice;
    const text = mount(<WorkspaceSettings initialTab="members" countryCodes={[]} />).text();
    business.is_practice = false;
    expect(text.includes('Nothing goes out, so nobody can be invited.')).toBe(isPractice);
    expect(text.includes('Invite Member')).toBe(!isPractice);
});

it('says when a waiting delivery is tried again', () => {
    const replay = (change: Partial<WebhookDeliveryItem>, is_active = true) => {
        const page = mount(
            <WorkspaceSettings
                initialTab="webhooks"
                countryCodes={[]}
                webhooks={[{ ...hook, is_active }]}
                initialWebhookDeliveries={{ hook: [{ ...delivery, status: 'pending', ...change }] }}
                initialExpandedWebhookId="hook"
            />,
        );
        const { disabled, title } = page.find((props) => /replay|deliver|next try/i.test(String(props.title)));
        return { text: page.text(), disabled, title };
    };
    const next = 'Next try at 2026-12-01 01:05:09 UTC';
    const next_retry_at = '2026-12-01T01:05:09.123456Z';

    const waiting = replay({ next_retry_at });
    expect(waiting.text).toContain(next);
    expect(waiting).toMatchObject({ disabled: true, title: next });

    const queued = replay({ next_retry_at: null });
    expect(queued.text).not.toContain('Next try');
    expect(queued).toMatchObject({ disabled: true, title: 'Delivery is already queued' });

    const paused = replay({ next_retry_at }, false);
    expect(paused.text).not.toContain('Next try');
    expect(paused).toMatchObject({ disabled: true, title: 'Resume endpoint before replaying deliveries' });
});

it('says which months this business year has', () => {
    vi.useFakeTimers({ now: new Date('2026-12-26T00:00:00Z') });
    const settings = (month: number) => mount(<WorkspaceSettings countryCodes={['PH']} fiscalYearStartMonth={month} />);
    expect(settings(7).text()).toContain('This year: Jul 2026 to Jun 2027');
    expect(settings(1).text()).toContain('This year: 2026');
    vi.useRealTimers();
});

it('shows how long each API token works', () => {
    vi.useFakeTimers({ now: new Date('2026-12-26T00:00:00Z') });
    const tokens = (expires_at: string | null) =>
        mount(
            <WorkspaceSettings initialTab="tokens" countryCodes={[]} apiTokens={[{ ...token, expires_at }]} />,
        ).text();
    expect(tokens('2027-12-26T08:00:00Z')).toMatch(/Active.*Last day 2027-12-26/);
    expect(tokens('2026-12-25T08:00:00Z')).toMatch(/Ended.*Last day 2026-12-25/);
    expect(tokens(null)).toMatch(/Active.*No end/);
    vi.useRealTimers();
});

it('asks for a token of one year unless told otherwise', async () => {
    const page = mount(<WorkspaceSettings initialTab="tokens" countryCodes={[]} apiTokens={[token]} />);
    fetch.mockResolvedValueOnce(Response.json({ token, plaintext_token: 'bks_1' }, { status: 201 }));
    page.click('New API Token');
    page.change('api-token-name', 'Second');
    page.click('Generate Token');
    await vi.waitFor(() => expect(showToast).toHaveBeenCalled());
    const [, request] = fetch.mock.lastCall as [string, { body: string }];
    expect(JSON.parse(request.body)).toMatchObject({ name: 'Second', expires_in: '1_year' });
});
