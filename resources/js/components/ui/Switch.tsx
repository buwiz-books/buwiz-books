interface SwitchProps {
    on: boolean;
    onChange: (on: boolean) => void;
    /** The ID of the element with its name. */
    labelledBy: string;
    describedBy?: string;
    /** Takes no clicks, but keeps the focus. */
    busy?: boolean;
}

export function Switch({ on, onChange, labelledBy, describedBy, busy = false }: SwitchProps) {
    return (
        <button
            type="button"
            role="switch"
            aria-checked={on}
            aria-labelledby={labelledBy}
            aria-describedby={describedBy}
            aria-disabled={busy}
            onClick={() => !busy && onChange(!on)}
            className={`relative h-6 w-11 shrink-0 cursor-pointer rounded-full transition-colors before:absolute before:-inset-2.5 focus-visible:ring-2 focus-visible:ring-[#2a9d8f] focus-visible:ring-offset-2 focus-visible:outline-none aria-disabled:cursor-default motion-reduce:transition-none dark:focus-visible:ring-offset-slate-900 ${on ? 'bg-[#2a9d8f]' : 'bg-slate-500'}`}
        >
            <span
                aria-hidden
                className={`absolute top-0.5 left-0.5 h-5 w-5 rounded-full bg-white shadow-sm transition-transform motion-reduce:transition-none ${on ? 'translate-x-5' : ''}`}
            />
        </button>
    );
}
