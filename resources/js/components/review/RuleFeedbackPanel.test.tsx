import type { ComponentProps } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { mount } from '@/components/reconciliations/testMount';
import { RuleFeedbackPanel } from './RuleFeedbackPanel';

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({ Link: 'a' }));
vi.mock('@/components/ui/Combobox', () => ({ Combobox: 'select' }));

type Props = ComponentProps<typeof RuleFeedbackPanel>;

const item = {
    id: 'item-1',
    ingestion_state: 'normalized',
    review_state: 'ready',
    commit_state: 'ready_to_commit',
} as Props['item'];

function open(answer: () => Response) {
    const sent: Record<string, string | null>[] = [];
    vi.stubGlobal(
        'fetch',
        vi.fn(async (url: string, init?: RequestInit) => {
            if (init?.method === 'POST') {
                sent.push(JSON.parse(init.body as string));
                return answer();
            }
            return Response.json(url.endsWith('/parties') ? { parties: [] } : { events: [] });
        }),
    );
    const page = mount(
        <RuleFeedbackPanel
            slug="demo"
            item={item}
            envelope={{ target_kind: 'ledger_transaction_candidate' } as Props['envelope']}
            detail={
                {
                    item,
                    staging_assignment: { assigned_account_id: 'food', assigned_tags: [] },
                    open_proposal_effects: [],
                } as unknown as Props['detail']
            }
            detailLoading={false}
            accounts={[]}
            financialAccounts={[]}
            workspaceRole="owner"
            onDetailReload={() => {}}
            onQueueChanged={() => {}}
        />,
    );
    const press = async (label: string) => {
        const before = sent.length;
        page.click(label);
        await vi.waitFor(() => {
            expect(sent).toHaveLength(before + 1);
            expect(page.find((props) => 'maxLength' in props).disabled).toBe(false);
        });
    };
    const choose = (id: string) =>
        (page.find((props) => props.ariaLabel === 'Correct category target').onChange as (id: string) => void)(id);
    const explain = (value: string) =>
        (page.find((props) => 'maxLength' in props).onChange as (event: unknown) => void)({ target: { value } });
    return { sent, press, choose, explain };
}

const lost = () => {
    throw new TypeError('Failed to fetch');
};

afterEach(() => vi.unstubAllGlobals());

it('repeats a correction with its key, and sends a changed one with another', async () => {
    const { sent, press, choose, explain } = open(lost);
    choose('fuel');
    await press('Apply exact category');
    await press('Apply exact category');
    choose('power');
    await press('Apply exact category');
    explain('It is the electric bill');
    await press('Apply exact category');
    expect(sent.map((body) => body.target_account_id)).toEqual(['fuel', 'fuel', 'power', 'power']);
    const [first, repeated, changed, explained] = sent.map((body) => body.idempotency_key);
    expect(repeated).toBe(first);
    expect(new Set([first, changed, explained]).size).toBe(3);
});

it('repeats negative feedback with its key, and sends another reason with another', async () => {
    const { sent, press, explain } = open(lost);
    await press('Not this current category');
    await press('Not this current category');
    explain('It is not food');
    await press('Not this current category');
    const [first, repeated, explained] = sent.map((body) => body.idempotency_key);
    expect(repeated).toBe(first);
    expect(explained).not.toBe(first);
});
