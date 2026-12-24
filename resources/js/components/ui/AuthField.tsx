import { useId, useState } from 'react';
import type { ComponentProps } from 'react';
import { Eye, EyeOff } from 'lucide-react';

interface AuthFieldProps extends Omit<ComponentProps<'input'>, 'id' | 'className'> {
    label: string;
    error?: string;
}

/** A labelled input for the sign-in pages. A password can be shown. */
export function AuthField({ label, error, type, ...input }: AuthFieldProps) {
    const id = useId();
    const [shown, setShown] = useState(false);
    const isPassword = type === 'password';

    return (
        <div>
            <label htmlFor={id} className="mb-1.5 block text-xs font-semibold text-slate-700 dark:text-slate-300">
                {label}
            </label>
            <div className="relative">
                <input
                    {...input}
                    id={id}
                    type={isPassword && shown ? 'text' : type}
                    aria-invalid={Boolean(error)}
                    aria-describedby={error ? `${id}-error` : undefined}
                    className={`w-full rounded-xl border border-slate-200 bg-white py-2.5 pl-3.5 text-sm text-slate-900 transition-colors read-only:bg-slate-50 read-only:text-slate-500 focus:border-[#2a9d8f] focus:ring-2 focus:ring-[#2a9d8f]/15 focus:outline-none dark:border-slate-700 dark:bg-slate-800/80 dark:text-slate-100 dark:read-only:bg-slate-800/40 dark:read-only:text-slate-400 ${isPassword ? 'pr-10' : 'pr-3.5'}`}
                />
                {isPassword && (
                    <button
                        type="button"
                        onClick={() => setShown((prev) => !prev)}
                        aria-label={shown ? 'Hide password' : 'Show password'}
                        className="absolute top-1/2 right-2.5 -translate-y-1/2 rounded-lg p-1 text-slate-400 hover:text-slate-600 dark:hover:text-slate-200"
                    >
                        {shown ? <EyeOff className="h-4 w-4" /> : <Eye className="h-4 w-4" />}
                    </button>
                )}
            </div>
            {error && (
                <p id={`${id}-error`} role="alert" className="mt-1 text-xs text-red-600 dark:text-red-400">
                    {error}
                </p>
            )}
        </div>
    );
}
