import type { ReactNode } from 'react';
import { useTexts } from '@/lib/texts';
import type { Act } from '@/lib/act';
import type { ActView } from '@/types/act';

export const LABEL = 'mb-1.5 block text-sm font-semibold text-slate-700 dark:text-slate-300';
export const BOX =
    'min-h-12 w-full rounded-xl border bg-white px-3.5 text-slate-900 focus:border-[#2a9d8f] focus:ring-2 focus:ring-[#2a9d8f]/25 focus:outline-none disabled:bg-slate-100 disabled:opacity-100 dark:bg-slate-950 dark:text-slate-100 dark:scheme-dark dark:disabled:bg-slate-800';
export const EDGE = 'border-slate-300 dark:border-slate-700';
export const EDGE_WRONG = 'border-red-500 dark:border-red-400';
const PICKED =
    'has-checked:border-[var(--color-app-action-primary)] has-checked:bg-[var(--color-app-action-primary)] has-checked:text-white dark:has-checked:border-[var(--color-app-action-primary)] dark:has-checked:bg-[var(--color-app-action-primary)]';
export const CHIP = `relative flex min-h-11 cursor-pointer items-center justify-center rounded-xl border bg-white px-4 text-base font-medium text-slate-800 has-focus-visible:ring-2 has-focus-visible:ring-[#2a9d8f] has-focus-visible:ring-offset-2 has-disabled:cursor-default has-disabled:not-has-checked:bg-slate-100 dark:bg-slate-950 dark:text-slate-100 dark:has-focus-visible:ring-offset-slate-900 dark:has-disabled:not-has-checked:bg-slate-800 ${PICKED}`;
/** The browser's own box lies unseen over the whole chip, so it takes the tap and the keyboard. */
export const CHIP_INPUT = 'absolute inset-0 m-0 size-full cursor-pointer opacity-0 disabled:cursor-default';

/** What the blanks of a card need of it. */
export interface Card {
    view: ActView;
    act: Pick<Act, 'change' | 'hasBox'>;
}

interface BlankProps {
    card: Card;
    name: string;
    label: string;
}

export function whyOf({ view }: Card, name: string): string | undefined {
    if (view.says?.kind !== 'needs_blank') return undefined;
    return view.says.blanks.find((blank) => blank.name === name)?.why;
}

/**
 * The sentences of the door for the boxes of one list: `at` has the one for a field of a line, or for any field of it, and
 * `whole` the one that is about no box alone.
 */
export function whyOfLines({ view }: Card, name: string) {
    const needs = view.says?.kind === 'needs_blank' ? view.says.blanks.find((blank) => blank.name === name) : undefined;
    return {
        whole: needs?.lines ? undefined : needs?.why,
        at: (position: number, field?: string) =>
            needs?.lines?.find(({ line, blank }) => line === position + 1 && (!field || blank === field))?.why,
    };
}

export function Why({ id, why }: { id: string; why?: string }) {
    const { said } = useTexts();
    if (!why) return null;
    return (
        <p id={`${id}-why`} role="alert" className="mt-1.5 text-sm font-medium text-red-700 dark:text-red-300">
            {said(why)}
        </p>
    );
}

interface TextBlankProps extends BlankProps {
    kind: 'money' | 'words' | 'day' | 'time';
    isBig?: boolean;
    /** What counts while the blank is empty. */
    placeholder?: string;
}

export function TextBlank({ card, name, label, kind, isBig = false, placeholder }: TextBlankProps) {
    const why = whyOf(card, name);
    return (
        <div>
            <label htmlFor={name} className={LABEL}>
                {label}
            </label>
            <input
                id={name}
                type={kind === 'day' ? 'date' : kind === 'time' ? 'time' : 'text'}
                inputMode={kind === 'money' ? 'decimal' : undefined}
                autoComplete="off"
                placeholder={placeholder}
                value={card.view.blanks[name] as string}
                readOnly={card.view.busy}
                onChange={(event) => card.act.change({ [name]: event.target.value })}
                aria-invalid={Boolean(why)}
                aria-describedby={why ? `${name}-why` : undefined}
                className={`${BOX} ${why ? EDGE_WRONG : EDGE} ${isBig ? 'tabular-figures h-20 text-4xl font-bold' : 'text-base'}`}
            />
            <Why id={name} why={why} />
        </div>
    );
}

interface Option {
    id: string;
    name: string;
}

interface OptionsProps extends BlankProps {
    options: Option[];
    alsoChange?: (id: string) => Record<string, string | boolean>;
}

/** Whether a choice holds something that is not offered any more. */
function isGone(value: unknown, options: Array<{ id: string }>): boolean {
    return value !== '' && !options.some(({ id }) => id === value);
}

/**
 * The mark "—" of a choice that is not offered any more, in a list, among chips or over an empty text field.
 *
 * Decided: it is a mark and never a value, because what stands in a field is what the door gets. The price is that an
 * empty text field needs a text over it.
 */
export function GoneMark({ id, value, as }: { id: string; value: string; as: 'option' | 'chip' | 'text' }) {
    const { t } = useTexts();
    const words = t('Not offered any more');
    switch (as) {
        case 'option':
            return (
                <option value={value} aria-label={words}>
                    —
                </option>
            );
        case 'chip':
            return (
                <label className={`${CHIP} ${EDGE}`}>
                    <input
                        id={`${id}-gone`}
                        type="radio"
                        name={id}
                        aria-label={words}
                        checked
                        readOnly
                        className={CHIP_INPUT}
                    />
                    —
                </label>
            );
        case 'text':
            return (
                <span
                    id={`${id}-gone`}
                    role="img"
                    aria-label={words}
                    className="pointer-events-none absolute inset-y-0 left-3.5 flex items-center text-base"
                >
                    —
                </span>
            );
    }
}

export function GoneChip({ card, name, options }: Pick<OptionsProps, 'card' | 'name' | 'options'>) {
    const value = card.view.blanks[name];
    return isGone(value, options) ? <GoneMark id={name} value={value as string} as="chip" /> : null;
}

/** What a list offers, and first the choice that it holds and does not offer any more. */
export function Options({ id, value, none, options }: { id: string; value: string; none: string; options: Option[] }) {
    return (
        <>
            {isGone(value, options) && <GoneMark id={id} value={value} as="option" />}
            <option value="">{none}</option>
            {options.map((option) => (
                <option key={option.id} value={option.id}>
                    {option.name}
                </option>
            ))}
        </>
    );
}

export function ChipsBlank({ card, name, label, options, alsoChange }: OptionsProps) {
    const why = whyOf(card, name);
    return (
        <Group name={name} label={label} why={why}>
            <GoneChip card={card} name={name} options={options} />
            {options.map((option) => (
                <label key={option.id} className={`${CHIP} ${why ? EDGE_WRONG : EDGE}`}>
                    <input
                        id={`${name}-${option.id}`}
                        type="radio"
                        name={name}
                        checked={card.view.blanks[name] === option.id}
                        onChange={() => card.act.change({ [name]: option.id, ...alsoChange?.(option.id) })}
                        className={CHIP_INPUT}
                    />
                    {option.name}
                </label>
            ))}
        </Group>
    );
}

export function Group({
    name,
    label,
    why,
    children,
}: {
    name: string;
    label: string;
    why?: string;
    children: ReactNode;
}) {
    return (
        <fieldset aria-describedby={why ? `${name}-why` : undefined}>
            <legend className={LABEL}>{label}</legend>
            <div className="flex flex-wrap gap-2">{children}</div>
            <Why id={name} why={why} />
        </fieldset>
    );
}

export function PickBlank({ card, name, label, options, none }: BlankProps & { options: Option[]; none: string }) {
    const why = whyOf(card, name);
    const value = card.view.blanks[name] as string;
    return (
        <div>
            <label htmlFor={name} className={LABEL}>
                {label}
            </label>
            <select
                id={name}
                value={value}
                onChange={(event) => card.act.change({ [name]: event.target.value })}
                aria-invalid={Boolean(why)}
                aria-describedby={why ? `${name}-why` : undefined}
                className={`${BOX} text-base ${why ? EDGE_WRONG : EDGE}`}
            >
                <Options id={name} value={value} none={none} options={options} />
            </select>
            <Why id={name} why={why} />
        </div>
    );
}

export function YesNoChip({
    card,
    name,
    label,
    alsoOff,
}: BlankProps & {
    alsoOff?: Record<string, string>;
}) {
    return (
        <label className={`${CHIP} ${EDGE}`}>
            <input
                id={name}
                type="checkbox"
                checked={card.view.blanks[name] === true}
                onChange={(event) =>
                    card.act.change({ [name]: event.target.checked, ...(event.target.checked ? undefined : alsoOff) })
                }
                className={CHIP_INPUT}
            />
            {label}
        </label>
    );
}
