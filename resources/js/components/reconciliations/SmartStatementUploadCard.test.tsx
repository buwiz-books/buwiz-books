import { afterEach, expect, it, vi } from 'vitest';
import type { FinancialAccountOption } from '@/types/books';
import SmartStatementUploadCard from './SmartStatementUploadCard';
import { mount } from './testMount';

vi.mock('react', async (original) => ({
    ...(await original<object>()),
    ...(await import('./testMount')).testHooks,
}));
vi.mock('@/components/ui/Toast', () => ({ useToast: () => ({ showToast: vi.fn() }) }));
vi.mock('@inertiajs/react', async (original) => ({
    ...(await original<object>()),
    usePage: () => ({ props: { workspace: { slug: 'acme', role: 'owner' } } }),
}));

afterEach(() => vi.unstubAllGlobals());

const account = { id: 'fa-1', name: 'Operating account' } as FinancialAccountOption;

async function upload(answer: Response, shown = 'Choose another file') {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(answer));
    const card = mount(<SmartStatementUploadCard slug="acme" financialAccounts={[account]} />);
    const pick = card.find((props) => props.type === 'file').onChange as (event: unknown) => void;
    pick({ target: { files: [new File(['statement'], 'november.pdf')], value: '' } });
    await vi.waitFor(() => expect(card.text()).toContain(shown));
    return card;
}

it('offers the manual form when no statement can be read now, and opens it', async () => {
    const card = await upload(Response.json({ message: 'No Vision model is set up.' }, { status: 503 }));
    expect(card.text()).toContain('No Vision model is set up.');
    expect(card.text()).not.toContain('Select account…');

    card.click('Enter manually without extraction');
    expect(card.find((props) => props.id === 'smart-upload-account').value).toBe('');
    expect(card.text()).toContain('Operating account');
    expect(card.text()).not.toContain('Enter manually without extraction');
});

it('does not offer the manual form for a file that is no statement', async () => {
    const card = await upload(Response.json({ message: 'This is not a bank statement.' }, { status: 422 }));
    expect(card.text()).not.toContain('Enter manually without extraction');
});

it('says why a picture cannot be read', async () => {
    const reason = 'The picture has too many pixels to read; upload a smaller one';
    const card = await upload(Response.json({ message: reason }, { status: 422 }));
    expect(card.text()).toContain(reason);
});

it('says where another read of the file is imported and links to it', async () => {
    const sentence = 'This statement was already imported into Operating account from another read of the same file.';
    const card = await upload(Response.json({ message: 'No Vision model is set up.' }, { status: 503 }));
    card.click('Enter manually without extraction');
    card.change('smart-upload-account', 'fa-1');
    card.change('smart-upload-start-date', '2026-12-01');
    card.change('smart-upload-end-date', '2026-12-31');
    card.change('smart-upload-ending-balance', '100');
    const redirect_url = '/w/acme/reconciliations/rec-1';
    const refused = Response.json({ message: sentence, redirect_url }, { status: 409 });
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(refused));
    card.click('Upload & auto-match');
    await vi.waitFor(() => expect(card.text()).toContain(sentence));
    expect(card.find((props) => props.href === redirect_url)).toBeTruthy();
});

it('says to wait when there were too many uploads', async () => {
    const limited = () => Response.json({ message: 'Too Many Attempts.' }, { status: 429 });
    const wait = 'Too many requests. Try again in a minute.';
    const refusedAtOnce = await upload(limited(), wait);
    expect(refusedAtOnce.text()).not.toContain('Too Many Attempts.');

    const card = await upload(Response.json({ message: 'No Vision model is set up.' }, { status: 503 }));
    card.click('Enter manually without extraction');
    card.change('smart-upload-account', 'fa-1');
    card.change('smart-upload-start-date', '2026-11-01');
    card.change('smart-upload-end-date', '2026-11-30');
    card.change('smart-upload-ending-balance', '100');
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(limited()));
    card.click('Upload & auto-match');
    await vi.waitFor(() => expect(card.text()).toContain(wait));
    expect(card.text()).not.toContain('Too Many Attempts.');
});

it('opens the manual form with one line when reading by AI is turned off', async () => {
    const card = await upload(
        Response.json({ extraction_id: null, extraction: null, extraction_error: 'turned_off', reasons: [] }),
        'Reading statements by AI is turned off',
    );
    expect(card.find((props) => props.id === 'smart-upload-account')).toBeTruthy();
    expect(card.text()).not.toContain('Automatic extraction');
});
