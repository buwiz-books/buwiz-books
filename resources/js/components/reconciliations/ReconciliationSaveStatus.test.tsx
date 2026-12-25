import { renderToStaticMarkup } from 'react-dom/server';
import { expect, it } from 'vitest';
import { ReconciliationSaveStatus } from './ReconciliationSaveStatus';

const render = (isBusy: boolean, isDirty: boolean) =>
    renderToStaticMarkup(<ReconciliationSaveStatus isBusy={isBusy} isDirty={isDirty} />);

it('says that everything is saved only without unsaved edits', () => {
    expect(render(false, false)).toContain('All changes saved');
    expect(render(false, true)).toContain('Unsaved changes');
    expect(render(true, true)).toContain('Saving changes');
});
