import type { ReactNode } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { mount } from '@/components/reconciliations/testMount';
import type { FinancialAccountOption, ReconciliationSummary } from '@/types/books';
import ReconciliationsIndex from './Index';

const showToast = vi.hoisted(() => vi.fn());

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('@/components/reconciliations/testMount')).testHooks,
}));
vi.mock('@inertiajs/react', () => ({
    Head: 'title',
    Link: 'a',
    router: { reload: vi.fn() },
    usePage: () => ({
        props: { workspace: { slug: 'acme', role: 'owner', functional_currency: 'PHP', timezone: 'Asia/Manila' } },
    }),
}));
vi.mock('@/layouts/AppLayout', () => ({ AppLayout: ({ children }: { children: ReactNode }) => children }));
vi.mock('@/components/ui/Toast', () => ({ useToast: () => ({ showToast }) }));
vi.mock('@/components/ui/Modal', () => ({
    Modal: ({ open, children, footer }: { open: boolean; children: ReactNode; footer?: ReactNode }) =>
        open ? [children, footer] : null,
}));
vi.mock('@/components/reconciliations/SmartStatementUploadCard', () => ({ default: () => null }));
vi.mock('@/components/shared/ManageCloseModal', () => ({ ManageCloseModal: () => null }));

afterEach(() => vi.unstubAllGlobals());

const account = { id: 'fa-1', name: 'Operating account', currency_code: 'PHP' } as FinancialAccountOption;

it('starts a reconciliation only with an ending balance that is a number', async () => {
    const fetch = vi.fn(async (_url: string, _request: RequestInit) => Response.json({}));
    vi.stubGlobal('fetch', fetch);
    const page = mount(<ReconciliationsIndex financialAccounts={[account]} />);
    const submit = () =>
        (page.find((props) => 'onSubmit' in props).onSubmit as (event: unknown) => void)({ preventDefault: vi.fn() });

    page.click('Start Reconciliation');
    page.change('recon-balance', '12,50');
    expect(page.find((props) => props.id === 'recon-balance').value).toBe('12,50');
    expect(page.text()).toContain('Enter a number, such as 1,000.50.');
    expect(page.find((props) => props.type === 'submit').disabled).toBe(true);
    submit();
    expect(fetch).not.toHaveBeenCalled();

    page.change('recon-balance', '-₱1,250.75');
    expect(page.text()).not.toContain('Enter a number');
    submit();
    expect(JSON.parse(fetch.mock.calls[0][1].body as string)).toMatchObject({ statement_ending_balance: '-1250.75' });
    await vi.waitFor(() => expect(showToast).toHaveBeenCalled());
});

it('lists a cancelled reconciliation and offers its month again', () => {
    const cancelled = {
        id: 'rec-1',
        financial_account_id: 'fa-1',
        financial_account_name: 'Operating account',
        currency_code: 'PHP',
        statement_start_date: '2026-11-01',
        statement_end_date: '2026-11-30',
        statement_ending_balance: '1300',
        difference: '300',
        status: 'cancelled',
    } as ReconciliationSummary;
    const page = mount(
        <ReconciliationsIndex year={2026} financialAccounts={[account]} reconciliations={[cancelled]} />,
    );
    expect(page.text()).toContain('Cancelled');
    expect(page.find((props) => String(props.href).endsWith('/reconciliations/rec-1')).children).toBe(
        'Operating account',
    );
    expect(
        page.find((props) => props['aria-label'] === 'Start Nov 2026 reconciliation for Operating account'),
    ).toBeTruthy();
});
