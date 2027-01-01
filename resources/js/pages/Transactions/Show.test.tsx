import type { ReactNode } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { JournalDraftLine } from '@/components/transactions/helpers';
import type { JournalEntryDetail, JournalLineItem } from '@/types/books';
import { press } from './recordButtons';
import TransactionsShow from './Show';

type Send = (url: string, body: object, options: { onError: (errors: Record<string, string>) => void }) => void;

const form = vi.hoisted(() => ({ lines: [] as unknown[] }));
const page = vi.hoisted(() => ({ put: vi.fn<Send>(), post: vi.fn<Send>(), showToast: vi.fn() }));

vi.mock('react/jsx-dev-runtime', async (load) => (await import('./recordButtons')).recordButtons(await load()));
vi.mock('@/components/ui/Toast', () => ({ useToast: () => ({ showToast: page.showToast }) }));
vi.mock('@inertiajs/react', () => ({
    Head: () => null,
    Link: ({ href, children }: { href: string; children: ReactNode }) => <a href={href}>{children}</a>,
    router: { put: page.put, post: page.post },
    usePage: () => ({
        props: {
            auth: { user: { id: '1' } },
            workspace: { slug: 'acme', functional_currency: 'PHP', role: 'owner', timezone: 'Asia/Manila' },
        },
    }),
}));
vi.mock('@/layouts/AppLayout', () => ({ AppLayout: ({ children }: { children: ReactNode }) => children }));
vi.mock('@/hooks/useWorkspaceRealtime', () => ({ useWorkspaceRealtime: () => ({ hasPendingUpdate: false }) }));
vi.mock('@/components/transactions/JournalForm', () => ({
    JournalForm: ({ lines }: { lines: JournalDraftLine[] }) => {
        form.lines = lines;
        return null;
    },
}));

function line(overrides: Partial<JournalLineItem>): JournalLineItem {
    return {
        line_number: 1,
        account_id: 'cash',
        debit: '0.00000000',
        credit: '0.00000000',
        currency_code: 'PHP',
        exchange_rate: '1',
        foreign_debit: '0',
        foreign_credit: '0',
        ...overrides,
    };
}

function entryOf(overrides: Partial<JournalEntryDetail>): JournalEntryDetail {
    return {
        id: 'entry-1',
        entry_number: 'JV-0001',
        entry_date: '2026-06-30',
        transaction_type: 'journal',
        status: 'draft',
        description: 'Rent',
        currency_code: 'PHP',
        total_debit: '800.00',
        total_credit: '800.00',
        line_count: 2,
        lines: [
            line({ id: 'line-1', debit: '800.00000000' }),
            line({ id: 'line-2', line_number: 2, credit: '800.00000000' }),
        ],
        ...overrides,
    };
}

function show(overrides: Partial<JournalEntryDetail>) {
    return renderToStaticMarkup(<TransactionsShow entry={entryOf(overrides)} />);
}

beforeEach(() => {
    vi.clearAllMocks();
});

describe('the entry page', () => {
    it('keeps the id of each stored line', () => {
        show({});

        expect(form.lines).toMatchObject([{ line_id: 'line-1' }, { line_id: 'line-2' }]);
    });

    it('starts a new form for a new version of the entry', () => {
        const formOf = (updated_at: string) => TransactionsShow({ entry: entryOf({ updated_at }) }).props.children;

        expect(formOf('10:00').key).toBe(formOf('10:00').key);
        expect(formOf('10:00').key).not.toBe(formOf('10:05').key);
    });

    it('saves and posts the version that it shows', () => {
        show({ updated_at: '10:00' });
        press('Save Draft');
        press('Post Entry');

        expect(page.put).toHaveBeenCalledWith(
            '/w/acme/transactions/entry-1',
            expect.objectContaining({ expected_updated_at: '10:00' }),
            expect.anything(),
        );
        expect(page.post).toHaveBeenCalledWith(
            '/w/acme/transactions/entry-1/post',
            { expected_updated_at: '10:00' },
            expect.anything(),
        );
    });

    it('says what became of a draft that someone else changed', () => {
        show({});
        for (const [button, send, outcome] of [
            ['Save Draft', page.put, 'your changes were not saved'],
            ['Post Entry', page.post, 'it was not posted'],
        ] as const) {
            press(button);
            send.mock.lastCall?.[2].onError({ form: 'This entry has changed since it was read.' });

            expect(page.showToast).toHaveBeenLastCalledWith(
                `Someone else changed this entry, so ${outcome}. The page now shows the latest version.`,
                { icon: 'error' },
            );
        }
    });

    it('does not save a draft with an incomplete line', () => {
        show({ lines: [line({ id: 'line-1', debit: '800' }), line({ id: 'line-2', account_id: '', credit: '800' })] });
        press('Save Draft');

        expect(page.put).not.toHaveBeenCalled();
        expect(page.showToast).toHaveBeenCalledWith('Line 2 has no account. Complete the line.', { icon: 'error' });
    });

    it('shows a number only for an entry that has one', () => {
        expect(show({ status: 'posted' })).toContain('JV-0001');

        const draft = show({ entry_number: null });
        expect(draft).toContain('Draft');
        expect(draft).not.toMatch(/null|font-mono text-base font-bold/);
    });

    it('offers no change of a reversal or of a reversed entry', () => {
        expect(show({ status: 'posted' })).toContain('Reverse / Amend');
        for (const link of [{ reverses_journal_id: 'original' }, { reversed_by_journal_id: 'reversal' }]) {
            const page = show({ status: 'posted', ...link });

            expect(page).toContain('Posted entry is immutable.');
            expect(page).not.toMatch(/Reverse \/ Amend|Void Entry|To amend/);
        }
    });

    it('says where to change an entry that was saved with a card', () => {
        const page = renderToStaticMarkup(<TransactionsShow entry={entryOf({ status: 'posted' })} savedByCard />);

        expect(page).toContain('Saved with a card. Change it there.');
        expect(page).not.toMatch(/Reverse \/ Amend|Void Entry|To amend/);
    });

    it('takes a save with a card back until it is taken back', () => {
        const withReceipt = (overrides: Partial<JournalEntryDetail>) =>
            renderToStaticMarkup(
                <TransactionsShow
                    entry={entryOf({ status: 'posted', ...overrides })}
                    savedByCard
                    receiptId="receipt-1"
                />,
            );

        expect(withReceipt({})).toContain('>Undo</button>');
        expect(withReceipt({ reversed_by_journal_id: 'reversal' })).not.toContain('Undo');
        expect(withReceipt({ reverses_journal_id: 'original' })).not.toContain('Undo');
        expect(show({ status: 'posted' })).not.toContain('Undo');
    });
});
