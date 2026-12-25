import type { ReactNode, RefObject } from 'react';
import { Search } from 'lucide-react';

interface Props {
    input: RefObject<HTMLInputElement | null>;
    label: string;
    list: string;
    placeholder: string;
    filter: string;
    options: { label: string; hint: string; run: () => void }[];
    position: number;
    truncateHints?: boolean;
    setFilter: (filter: string) => void;
    setPosition: (position: number) => void;
    close: ReactNode;
    children?: ReactNode;
}

/** A search field that keeps the focus while the arrow keys choose an option from the list below it. */
export function PanelOptions({
    input,
    label,
    list,
    placeholder,
    filter,
    options,
    position,
    truncateHints,
    setFilter,
    setPosition,
    close,
    children,
}: Props) {
    return (
        <>
            <div className="flex items-center gap-2 px-2">
                <Search size={16} />
                <input
                    ref={input}
                    className="min-w-0 flex-1 py-2 outline-none"
                    role="combobox"
                    aria-autocomplete="list"
                    aria-expanded={options.length > 0}
                    aria-controls="ba-option-list"
                    aria-activedescendant={options.length ? `ba-option-${position}` : undefined}
                    aria-label={label}
                    placeholder={placeholder}
                    value={filter}
                    onChange={(e) => setFilter(e.target.value)}
                    onKeyDown={(e) => {
                        if (e.nativeEvent.isComposing) return;
                        if (e.key === 'Enter') options[position]?.run();
                        if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
                            e.preventDefault();
                            const next =
                                (position + (e.key === 'ArrowDown' ? 1 : -1) + options.length) % (options.length || 1);
                            setPosition(next);
                            document.getElementById(`ba-option-${next}`)?.scrollIntoView({ block: 'nearest' });
                        }
                    }}
                />
                {close}
            </div>
            {children}
            <div className="max-h-[29dvh] overflow-auto">
                <div id="ba-option-list" role="listbox" aria-label={list}>
                    {options.map((option, i) => (
                        <button
                            className={`ba-row ${position === i ? 'ba-current' : ''}`}
                            key={i}
                            id={`ba-option-${i}`}
                            role="option"
                            aria-selected={position === i}
                            tabIndex={-1}
                            onClick={option.run}
                        >
                            <span className="truncate">{option.label}</span>
                            <small className={`ml-auto max-w-[50%] ${truncateHints ? 'truncate' : 'text-right'}`}>
                                {option.hint}
                            </small>
                        </button>
                    ))}
                </div>
                {!options.length && (
                    <p role="status" className="p-2">
                        No matches
                    </p>
                )}
            </div>
        </>
    );
}
