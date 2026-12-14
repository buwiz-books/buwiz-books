import { Plus, X } from 'lucide-react';
import { useId } from 'react';
import { field } from './presentation';

interface Props {
    item: 'tag' | 'value';
    values: string[];
    change: (values: string[]) => void;
    type?: 'text' | 'date';
    suggestions?: { id: string; name: string }[];
}

export function ValueList({ item, values, change, type = 'text', suggestions }: Props) {
    const listId = useId();
    const rows = values.length ? values : [''];
    return (
        <div className="grid min-w-0 flex-1 gap-1.5">
            {rows.map((value, index) => (
                <div key={index} className="flex min-w-0 items-center gap-1">
                    <input
                        className={`${field} flex-1`}
                        type={type}
                        aria-label={`${item === 'tag' ? 'Tag' : 'Match value'} ${index + 1}`}
                        placeholder={suggestions ? 'Choose or paste ID' : item === 'tag' ? 'Tag' : 'Value'}
                        list={suggestions ? listId : undefined}
                        value={value}
                        onChange={(e) => change(rows.map((v, i) => (i === index ? e.target.value : v)))}
                    />
                    {rows.length > 1 && (
                        <button
                            type="button"
                            aria-label={`Remove ${item} ${index + 1}`}
                            className="rounded-lg p-2 hover:bg-slate-100 dark:hover:bg-slate-800"
                            onClick={() => change(rows.filter((_, i) => i !== index))}
                        >
                            <X size={16} />
                        </button>
                    )}
                </div>
            ))}
            {suggestions && (
                <datalist id={listId}>
                    {suggestions.map(({ id, name }) => (
                        <option key={id} value={id} label={name} />
                    ))}
                </datalist>
            )}
            <button
                type="button"
                className="inline-flex items-center gap-1 justify-self-start py-1 text-sm font-medium text-emerald-800 disabled:opacity-50 dark:text-emerald-300"
                disabled={rows.some((row) => !row.trim())}
                onClick={() => change([...rows, ''])}
            >
                <Plus size={15} /> Add {item}
            </button>
        </div>
    );
}
