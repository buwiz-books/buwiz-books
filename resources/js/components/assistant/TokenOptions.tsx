export interface PickerOption {
    label: string;
    detail: string;
    select: () => void;
    invalid?: boolean;
}

interface Props {
    id: string;
    label: string;
    options: PickerOption[];
    position: number;
    busy: boolean;
    empty: string;
}

export function TokenOptions({ id, label, options, position, busy, empty }: Props) {
    return (
        <div id={id} role="listbox" aria-label={label} className="ba-options">
            {options.map((option, i) => (
                <button
                    key={i}
                    type="button"
                    role="option"
                    aria-selected={position === i}
                    data-picker-choice
                    disabled={busy}
                    id={`${id}-${i}`}
                    onClick={option.select}
                >
                    <span>{option.label}</span>
                    <small className={option.invalid ? 'ba-invalid' : ''}>{option.detail}</small>
                </button>
            ))}
            {!options.length && empty && <small role="status">{empty}</small>}
        </div>
    );
}
