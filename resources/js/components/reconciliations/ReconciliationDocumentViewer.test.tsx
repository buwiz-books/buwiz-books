import type { ComponentProps } from 'react';
import { expect, it, vi } from 'vitest';
import { ReconciliationDocumentViewer } from './ReconciliationDocumentViewer';
import { mount } from './testMount';

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('./testMount')).testHooks,
}));

function viewer(props: Partial<ComponentProps<typeof ReconciliationDocumentViewer>>) {
    const onRemoveStatement = vi.fn();
    const page = mount(
        <ReconciliationDocumentViewer
            imageUrl={null}
            boundingBoxes={[]}
            activeLineId={null}
            selectedLineId={null}
            currentPage={1}
            totalPages={1}
            readOnly={false}
            onPageChange={vi.fn()}
            onLineHover={vi.fn()}
            onLineSelect={vi.fn()}
            onRemoveStatement={onRemoveStatement}
            {...props}
        />,
    );
    return { page, onRemoveStatement };
}

it('removes the lines that stayed after their statement was removed', () => {
    const { page, onRemoveStatement } = viewer({ unmatchedLineCount: 2 });
    page.click('Remove Unmatched Lines');
    expect(page.text()).toContain('Delete 2 unmatched statement lines? Matched and ignored lines stay.');
    expect(page.text()).not.toContain('Also delete unmatched statement lines');
    expect(onRemoveStatement).not.toHaveBeenCalled();
    page.click('Delete Lines');
    expect(onRemoveStatement).toHaveBeenCalledExactlyOnceWith(true);
});

it('offers no removal of lines when none are left or the reconciliation is read-only', () => {
    expect(viewer({ unmatchedLineCount: 0 }).page.text()).not.toContain('Remove Unmatched Lines');
    expect(viewer({ unmatchedLineCount: 2, readOnly: true }).page.text()).not.toContain('Remove Unmatched Lines');
});

it('says what the removal of a statement deletes and that it is final', () => {
    const { page } = viewer({ documentUrl: '/statement.pdf' });
    const trash = page.find((props) => props['aria-label'] === 'Remove statement document');
    (trash.onClick as () => void)();
    expect(page.text()).toContain('The stored file and the pictures of its pages are deleted right away.');
    expect(page.text()).toContain('This can’t be undone.');
});

it('links the pages that stay as proof, also when nothing else is attached', () => {
    const { page } = viewer({ proofPages: [{ page_number: 2, url: '/proof/2' }] });
    expect(page.text()).toContain('Kept as proof from a removed statement:');
    expect(page.find((props) => props.href === '/proof/2')).toBeTruthy();
    expect(viewer({}).page.text()).not.toContain('Kept as proof');
});

it('keeps the lines of a statement that is attached unless the person asks for it', () => {
    const { page, onRemoveStatement } = viewer({ documentUrl: '/statement.pdf', unmatchedLineCount: 2 });
    expect(page.text()).not.toContain('Remove Unmatched Lines');
    const trash = page.find((props) => props['aria-label'] === 'Remove statement document');
    (trash.onClick as () => void)();
    page.click('Remove Statement');
    expect(onRemoveStatement).toHaveBeenCalledExactlyOnceWith(false);
});
