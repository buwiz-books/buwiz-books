import { useId, type ComponentProps } from 'react';
import { parseDecimalInput } from '@/lib/money';
import { inputClass } from './constants';
import { AMOUNT_HINT, SIGNED_AMOUNT_HINT } from './helpers';

interface AmountInputProps extends Omit<ComponentProps<'input'>, 'type' | 'inputMode' | 'value' | 'onChange'> {
    value: string;
    onChange: (value: string) => void;
    allowNegative?: boolean;
}

/** A field for an amount or a rate. It keeps what was typed and says so when that is not a number. */
export function AmountInput({ value, onChange, allowNegative = false, className = '', ...props }: AmountInputProps) {
    const hintId = useId();
    // Shown while typing, not on blur: a hint that moves the page under a click makes the click miss its button.
    const isInvalid = parseDecimalInput(value, { allowNegative }) === null;

    return (
        <>
            <input
                {...props}
                type="text"
                inputMode="decimal"
                value={value}
                onChange={(e) => onChange(e.target.value)}
                aria-invalid={isInvalid}
                aria-describedby={isInvalid ? hintId : undefined}
                className={`${inputClass} tabular-figures font-mono ${className}`}
            />
            {isInvalid && (
                <p id={hintId} className="mt-1 text-xs text-red-600 dark:text-red-400">
                    {allowNegative ? SIGNED_AMOUNT_HINT : AMOUNT_HINT}
                </p>
            )}
        </>
    );
}
