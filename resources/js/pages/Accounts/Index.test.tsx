import type { ComponentProps } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { beforeEach, expect, it, vi } from 'vitest';
import type { CategoryForm } from '@/components/accounts/CategoryForm';
import type { AccountItem } from '@/types/books';
import AccountsIndex from './Index';

type FormProps = ComponentProps<typeof CategoryForm>;

const mocks = vi.hoisted(() => ({ put: vi.fn(), form: undefined as unknown }));

vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<typeof import('@inertiajs/react')>()),
    Head: () => null,
    router: { put: mocks.put },
    usePage: () => ({
        props: { workspace: { slug: 'acme', role: 'owner', functional_currency: 'PHP', country_code: 'PH' } },
    }),
}));
vi.mock('@/layouts/AppLayout', () => ({ AppLayout: ({ children }: { children: React.ReactNode }) => children }));
vi.mock('@/hooks/useWorkspaceRealtime', () => ({ useWorkspaceRealtime: () => ({ hasPendingUpdate: false }) }));
vi.mock('@/components/assistant/api', () => ({ useAssistantSource: () => undefined }));
vi.mock('@/components/accounts/CategoryForm', async (original) => ({
    ...(await original<typeof import('@/components/accounts/CategoryForm')>()),
    CategoryForm: (props: unknown) => {
        mocks.form = props;
        return null;
    },
}));

const power: AccountItem = {
    id: 'power',
    name: 'Power',
    account_number: '60410',
    account_type: 'expense',
    subtype: 'utilities',
    is_active: true,
    is_system: false,
};

function editForm(account: AccountItem): FormProps {
    renderToStaticMarkup(<AccountsIndex accounts={[account]} initialSelectedId={account.id} initialMode="edit" />);
    return mocks.form as FormProps;
}

beforeEach(() => mocks.put.mockClear());

it('deactivates and activates a category through its active state', () => {
    editForm(power).onDeactivate?.();
    editForm({ ...power, is_active: false }).onDeactivate?.();
    expect(mocks.put.mock.calls.map(([url, body]) => [url, body])).toEqual([
        ['/w/acme/accounts/power/active', { is_active: false }],
        ['/w/acme/accounts/power/active', { is_active: true }],
    ]);
});

it('tells the form whether the category is a system category', () => {
    expect(editForm(power).isSystem).toBe(false);
    expect(editForm({ ...power, is_system: true }).isSystem).toBe(true);
});

it('saves only the fields that a category can change', () => {
    editForm(power).onSubmit({ name: 'Electricity', accountNumber: '60499', accountType: 'expense' });
    const [url, body] = mocks.put.mock.calls[0];
    expect(url).toBe('/w/acme/accounts/power');
    expect(body).toMatchObject({ name: 'Electricity' });
    expect(body).not.toHaveProperty('account_number');
    expect(body).not.toHaveProperty('account_type');
    expect(body).not.toHaveProperty('icon');
});
