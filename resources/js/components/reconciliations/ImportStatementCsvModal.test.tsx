import type { ReactNode } from 'react';
import { expect, it, vi } from 'vitest';
import { ImportStatementCsvModal } from './ImportStatementCsvModal';
import { mount } from './testMount';

vi.mock('react', async (original) => {
    const { testHooks } = await import('./testMount');
    return { ...(await original<object>()), ...testHooks };
});
vi.mock('@/components/ui/Modal', () => ({ Modal: ({ children }: { children: ReactNode }) => children }));

function render(accountKind: string) {
    return mount(
        <ImportStatementCsvModal accountKind={accountKind} open onClose={vi.fn()} onImport={vi.fn()} />,
    ).text();
}

it('says what the sign of an amount means for the kind of account', () => {
    expect(render('bank')).toContain('Positive amounts represent deposits');
    expect(render('credit_card')).toContain('Positive amounts represent charges');
});

it('imports nothing while a line cannot be read, and names that line', () => {
    const onImport = vi.fn(async () => []);
    const modal = mount(<ImportStatementCsvModal accountKind="bank" open onClose={vi.fn()} onImport={onImport} />);
    const paste = (amount: string) => {
        const text = modal.find((props) => props['aria-label'] === 'CSV text');
        const value = `date,description,amount\n2026-12-04,Rent,-10\n2026-12-05,Fee,${amount}`;
        (text.onChange as (event: unknown) => void)({ target: { value } });
    };
    const submit = () => {
        const form = modal.find((props) => 'onSubmit' in props);
        (form.onSubmit as (event: unknown) => void)({ preventDefault: vi.fn() });
    };

    paste('"12,50"');
    expect(modal.text()).toContain('Line 3: “12,50” is not an amount.');
    expect(modal.find((props) => props.type === 'submit').disabled).toBe(true);
    submit();
    expect(onImport).not.toHaveBeenCalled();

    paste('12.50');
    expect(modal.text()).not.toContain('Line 3');
    submit();
    expect(onImport).toHaveBeenCalledWith([
        expect.objectContaining({ amount: '-10' }),
        expect.objectContaining({ amount: '12.50' }),
    ]);
});
