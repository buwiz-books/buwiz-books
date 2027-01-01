import type { ReactNode } from 'react';
import { useTexts } from '@/lib/texts';
import type { Card } from '@/lib/act';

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

interface BlankProps {
    card: Card;
    name: string;
    label: string;
}

export function whyOf({ view }: Card, name: string): string | undefined {
    if (view.says?.kind !== 'needs_blank') return undefined;
    return view.says.blanks.find((blank) => blank.name === name)?.why;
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
}

export function TextBlank({ card, name, label, kind, isBig = false }: TextBlankProps) {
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

/** A kept card shows that it holds something that is not offered any more. */
export function GoneChip({ card, name, options }: Pick<OptionsProps, 'card' | 'name' | 'options'>) {
    const value = card.view.blanks[name];
    if (value === '' || options.some(({ id }) => id === value)) return null;
    return (
        <label className={`${CHIP} ${EDGE}`}>
            <input id={`${name}-gone`} type="radio" name={name} checked readOnly className={CHIP_INPUT} />—
        </label>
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
    const isGone = value !== '' && !options.some(({ id }) => id === value);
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
                {/* A kept card shows that it holds something that is not offered any more. */}
                {isGone && <option value={value}>—</option>}
                <option value="">{none}</option>
                {options.map((option) => (
                    <option key={option.id} value={option.id}>
                        {option.name}
                    </option>
                ))}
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
