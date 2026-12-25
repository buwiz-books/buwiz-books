import type { ReactNode } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it, vi } from 'vitest';
import { FinalizeReconciliationModal } from './FinalizeReconciliationModal';

vi.mock('@/components/ui/Modal', () => ({
    Modal: ({ children, footer }: { children: ReactNode; footer: ReactNode }) => (
        <>
            {children}
            {footer}
        </>
    ),
}));

function render(previousClosingBalance: string | null, openingBalance = '1400', currency = 'PHP') {
    return renderToStaticMarkup(
        <FinalizeReconciliationModal
            open
            openingBalance={openingBalance}
            previousClosingBalance={previousClosingBalance}
            currency={currency}
            isBusy={false}
            onCancel={vi.fn()}
            onConfirm={vi.fn()}
        />,
    );
}

it('asks for a reason when the opening balance is not the previous closing balance', () => {
    const html = render('1500.00000000');
    expect(html).toContain('1,400.00');
    expect(html).toContain('1,500.00');
    expect(html).toContain('<textarea');
    expect(html).toContain('disabled=""');
});

it('asks for a reason when only the third decimal of a dinar balance differs', () => {
    const html = render('100.00100000', '100.004', 'KWD');
    expect(html).toContain('100.004');
    expect(html).toContain('100.001');
    expect(html).toContain('<textarea');
});

it.each([['1400.00000000'], [null]])(
    'finalizes without a reason when the previous closing balance is %s',
    (closing) => {
        const html = render(closing);
        expect(html).not.toContain('<textarea');
        expect(html).not.toContain('disabled=""');
    },
);
