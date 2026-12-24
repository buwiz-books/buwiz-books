import { useId, useRef, useState } from 'react';
import type { ClipboardEvent, KeyboardEvent } from 'react';

const LENGTH = 6;
const toDigits = (text: string) => Array.from({ length: LENGTH }, (_, index) => text.charAt(index));

interface CodeInputProps {
    error?: string;
    onChange: (code: string) => void;
    onComplete: () => void;
}

/** A 6-digit code with one box per digit. A new `key` empties it. */
export function CodeInput({ error, onChange, onComplete }: CodeInputProps) {
    const [digits, setDigits] = useState(toDigits(''));
    const boxes = useRef<Array<HTMLInputElement | null>>([]);
    const errorId = useId();

    const fill = (next: string[]) => {
        setDigits(next);
        const code = next.join('');
        onChange(code);
        // Typing or pasting the same code again must not send it twice.
        if (code.length === LENGTH && code !== digits.join('')) onComplete();
    };

    const handleInput = (index: number, raw: string) => {
        const typed = raw.replace(/\D/g, '');
        // Autofill puts the whole code into the first box.
        if (typed.length === LENGTH) {
            fill(toDigits(typed));
            return;
        }
        const next = [...digits];
        next[index] = typed.slice(-1);
        if (typed) boxes.current[index + 1]?.focus();
        fill(next);
    };

    const handleKeyDown = (index: number, event: KeyboardEvent<HTMLInputElement>) => {
        if (event.key === 'Backspace' && !digits[index]) boxes.current[index - 1]?.focus();
    };

    const handlePaste = (event: ClipboardEvent<HTMLInputElement>) => {
        event.preventDefault();
        const pasted = event.clipboardData.getData('text').replace(/\D/g, '').slice(0, LENGTH);
        if (!pasted) return;
        boxes.current[Math.min(pasted.length, LENGTH - 1)]?.focus();
        fill(toDigits(pasted));
    };

    return (
        <>
            <div className="login-otp-row" role="group" aria-label="6-digit verification code" onPaste={handlePaste}>
                {digits.map((digit, index) => (
                    <input
                        key={index}
                        ref={(element) => {
                            boxes.current[index] = element;
                        }}
                        type="text"
                        inputMode="numeric"
                        maxLength={index === 0 ? LENGTH : 1}
                        aria-label={`Verification code digit ${index + 1}`}
                        aria-invalid={Boolean(error)}
                        aria-describedby={error && index === 0 ? errorId : undefined}
                        autoComplete={index === 0 ? 'one-time-code' : 'off'}
                        autoFocus={index === 0}
                        value={digit}
                        onFocus={(event) => event.currentTarget.select()}
                        // The digit stays selected after a second click or tap, so typing replaces it.
                        onMouseUp={(event) => event.preventDefault()}
                        onClick={(event) => event.currentTarget.select()}
                        // Unlike onChange, onInput also runs when the same digit is typed again.
                        onInput={(event) => handleInput(index, event.currentTarget.value)}
                        onKeyDown={(event) => handleKeyDown(index, event)}
                        className="login-otp-input"
                    />
                ))}
            </div>

            {error && (
                <p id={errorId} role="alert" className="text-center text-xs text-red-600 dark:text-red-400">
                    {error}
                </p>
            )}
        </>
    );
}
