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

async function upload(answer: Response, shown = 'Choose another file', accounts = [account]) {
    vi.stubGlobal('fetch', vi.fn().mockResolvedValue(answer));
    const card = mount(<SmartStatementUploadCard slug="acme" financialAccounts={accounts} />);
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

function readStatement(
    checkPassed: boolean,
    checkName = 'balance_equation',
    account: object = { currency_code: 'USD', financial_account_id: 'fa-usd' },
) {
    const check = { name: checkName, passed: checkPassed, severity: 'error', detail: null };
    return Response.json({
        extraction_id: 'read-1',
        confidence: 'medium',
        reasons: [],
        extraction: {
            status: 'completed',
            confidence: 'medium',
            classification: { is_statement: true, document_type: 'bank_statement', score: 0.9 },
            account,
            period: { start: '2026-11-01', end: '2026-11-30', derived_from_lines: false },
            balances: { opening: '100.00', closing: '200.00', total_credits: null, total_debits: null },
            pages: [],
            lines: [],
            checks: [check],
            reasons: [],
        },
    });
}

const accountsInTwoCurrencies = [
    { id: 'fa-usd', name: 'Dollar account', currency_code: 'USD' },
    { id: 'fa-php', name: 'Peso account', currency_code: 'PHP' },
] as FinancialAccountOption[];

it('turns auto-match off when a check of the statement failed', async () => {
    const note = 'Auto-match is off because a check of this statement failed.';
    const failed = await upload(readStatement(false), 'Confirm extraction', accountsInTwoCurrencies);
    expect(failed.text()).toContain(note);
    expect(failed.text()).not.toContain('Confirm extraction & auto-match');

    const passed = await upload(readStatement(true), 'Confirm extraction', accountsInTwoCurrencies);
    expect(passed.text()).toContain('Confirm extraction & auto-match');
    expect(passed.text()).not.toContain(note);
});

it('does not import a statement into an account in another currency', async () => {
    const card = await upload(readStatement(true), 'Confirm extraction', accountsInTwoCurrencies);
    const sentence = 'This statement is in USD, but Peso account is in PHP. Choose an account in USD.';
    expect(card.text()).not.toContain(sentence);

    card.change('smart-upload-account', 'fa-php');
    expect(card.text()).toContain(sentence);
    const { find } = card;
    expect(find((props) => 'disabled' in props && String(props.className).includes('rounded-xl')).disabled).toBe(true);
});

it('leaves the account to the person when the currency of the statement is unclear', async () => {
    const [, pesoAccount] = accountsInTwoCurrencies;
    const notRead = { currency_code: null, financial_account_id: null };
    const chosen = async (checkName: string) => {
        const card = await upload(readStatement(false, checkName, notRead), 'Confirm extraction', [pesoAccount]);
        return card.find((props) => props.id === 'smart-upload-account').value;
    };
    expect(await chosen('currency_code')).toBe('');
    expect(await chosen('balance_equation')).toBe('fa-php');
});
