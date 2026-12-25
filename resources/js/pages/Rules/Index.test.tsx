import { afterEach, expect, it, vi } from 'vitest';
import { mount } from '@/components/reconciliations/testMount';
import Index from './Index';

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({
    Head: () => null,
    Link: 'a',
    usePage: () => ({
        url: '/w/demo/rules?rule=rule-1',
        props: {
            workspace: { slug: 'demo', role: 'owner', functional_currency: 'PHP' },
            can_draft: true,
            can_post: true,
        },
    }),
}));
vi.mock('@/layouts/AppLayout', () => ({ AppLayout: ({ children }: { children: React.ReactNode }) => children }));

const version = (number: number) => ({
    id: `version-${number}`,
    rule_id: 'rule-1',
    version_number: number,
    canonical_ast_json: '{"condition":{"field":"direction","op":"eq","value":"outflow"},"actions":[]}',
    canonical_sha256: `hash-${number}`,
    priority: number * 10,
    provenance_summary: { name: `Name ${number}` },
});
const rule = {
    id: 'rule-1',
    status: 'enabled',
    lifecycle_version: 7,
    rule_origin: 'workspace',
    priority: 10,
    provenance_summary: { name: 'Name 1' },
    current_enabled_version_id: 'version-1',
    approved_version_id: 'version-1',
    revision_version_id: 'version-2',
    revision_status: 'approved',
    updated_at: '2026-12-25T00:00:00Z',
};

async function open() {
    const sent: unknown[] = [];
    vi.stubGlobal(
        'fetch',
        vi.fn(async (url: string, init?: RequestInit) => {
            if (init?.method === 'POST') {
                const { target_status, version_id, lifecycle_version } = JSON.parse(init.body as string);
                sent.push({ target_status, version_id, lifecycle_version });
                return Response.json({ status: target_status, version_number: 1 });
            }
            if (url.includes('/ingestion/')) return Response.json({ items: [] });
            const versions = [version(2), version(1)];
            return Response.json(
                url.endsWith('/rules')
                    ? {
                          rules: [rule],
                          versions,
                          simulation_summaries: [],
                          accounts: [],
                          parties: [],
                          financial_accounts: [],
                      }
                    : { rule, versions, events: [], approvals: [], simulations: [], feedback_provenance: [] },
            );
        }),
    );
    const page = mount(<Index />);
    await vi.waitFor(() => expect(page.text()).toContain('Enable rule'));
    return { page, sent };
}

afterEach(() => vi.unstubAllGlobals());

it('discards an approved revision after a confirmation', async () => {
    const { page, sent } = await open();
    page.click('Discard revision');
    expect(page.text()).toContain('Discard this revision?');
    page.click('Keep it');
    expect(page.text()).not.toContain('Discard this revision?');
    expect(sent).toEqual([]);

    page.click('Discard revision');
    page.click('Discard revision');
    await vi.waitFor(() =>
        expect(sent).toEqual([{ target_status: 'rejected', version_id: 'version-2', lifecycle_version: 7 }]),
    );
});

it('disables the live version while a revision is open', async () => {
    const { page, sent } = await open();
    page.click('Disable rule');
    await vi.waitFor(() =>
        expect(sent).toEqual([{ target_status: 'disabled', version_id: 'version-1', lifecycle_version: 7 }]),
    );
});

it('asks for the transactions of a rule test, and says where they come from', async () => {
    const { page } = await open();
    page.click('Test');
    expect(fetch).toHaveBeenCalledWith(
        '/w/demo/ingestion/items?limit=20&for_rule_test=true',
        expect.objectContaining({ credentials: 'same-origin' }),
    );
    expect(page.text()).toContain('Upload a statement under Reconciliations first.');
});

it('shows the live name with the priority and the name of the revision', async () => {
    const { page } = await open();
    expect(page.text()).toContain('Name once enabledName 2');
    expect(page.text()).toContain('Priority20');
});
