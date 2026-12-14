import { createContext, useContext, useId, useRef, useState } from 'react';
import { defineCatalog } from '@json-render/core';
import { defineRegistry, JSONUIProvider, Renderer } from '@json-render/react';
import { schema } from '@json-render/react/schema';
import { z } from 'zod';
import { ShieldCheck, ListChecks, ReceiptText } from 'lucide-react';
import { choice, financial, type Card } from './catalog';
import type { Snapshot } from './api';

const catalog = defineCatalog(schema, {
    components: {
        Financial: { props: financial, description: 'A snapshot selected by the user' },
        Choice: { props: choice, description: 'One or several answers and optional free text' },
        Approval: { props: z.strictObject({}), description: 'A Books-controlled, one-time permission request' },
    },
    actions: {},
});

export interface Approval {
    title: string;
    detail: string;
    before?: string;
    after?: string;
    run: () => void;
}
interface Interaction {
    snapshots?: Snapshot[];
    approval?: Approval;
    decide: (decision: string, answer?: string) => void;
}
const InteractionContext = createContext<Interaction | null>(null);

function Financial({ index }: { index: number }) {
    const item = useContext(InteractionContext)?.snapshots?.[index];
    if (!item) return null;
    return (
        <section className="ba-card">
            <h3>
                <ReceiptText size={17} />
                {item.label}
            </h3>
            <p className="ba-note">Attached snapshot · {item.kind}</p>
            <dl>
                {Object.entries(item.data)
                    .filter(([, value]) => value)
                    .map(([key, value]) => (
                        <div key={key}>
                            <dt>{key.replaceAll('_', ' ')}</dt>
                            <dd>{value}</dd>
                        </div>
                    ))}
            </dl>
        </section>
    );
}

function Choice({ question, options, multiple }: z.infer<typeof choice>) {
    const interaction = useContext(InteractionContext)!;
    const id = useId();
    const [picked, setPicked] = useState<string[]>([]);
    const [custom, setCustom] = useState('');
    const response = [...picked, custom.trim()].filter(Boolean).join('; ');
    return (
        <fieldset className="ba-card">
            <legend className="sr-only">{question}</legend>
            <h3>
                <ListChecks size={18} />
                {question}
            </h3>
            <p className="ba-note">{multiple ? 'Choose one or more' : 'Choose one'} or write your own answer.</p>
            {options.map((value) => (
                <label key={value}>
                    <input
                        name={id}
                        type={multiple ? 'checkbox' : 'radio'}
                        checked={picked.includes(value)}
                        onChange={(event) => {
                            if (!multiple) {
                                setCustom('');
                                setPicked([value]);
                            } else
                                setPicked(
                                    event.target.checked ? [...picked, value] : picked.filter((x) => x !== value),
                                );
                        }}
                    />
                    {value}
                </label>
            ))}
            <input
                type="text"
                aria-label="Custom answer"
                placeholder="Your answer"
                value={custom}
                maxLength={500}
                onChange={(event) => {
                    setCustom(event.target.value);
                    if (!multiple) setPicked([]);
                }}
            />
            <div className="ba-actions">
                <button onClick={() => interaction.decide('Dismissed')}>Dismiss</button>
                <button disabled={!response} onClick={() => interaction.decide('Answered', response)}>
                    Send answer
                </button>
            </div>
        </fieldset>
    );
}

function ApprovalCard() {
    const { approval, decide } = useContext(InteractionContext)!;
    const used = useRef(false);
    return (
        <section className="ba-card">
            <h3>
                <ShieldCheck size={18} />
                {approval?.title ?? 'Draft unavailable'}
            </h3>
            <p className="ba-note">
                {approval?.detail ?? 'Attach the current draft field and ask again. Nothing changed.'}
            </p>
            {approval?.after !== undefined && (
                <dl>
                    <div>
                        <dt>Current</dt>
                        <dd>{approval.before || 'Blank'}</dd>
                    </div>
                    <div>
                        <dt>Proposed</dt>
                        <dd>{approval.after}</dd>
                    </div>
                </dl>
            )}
            <div className="ba-actions">
                <button
                    onClick={() => {
                        used.current = true;
                        decide('Dismissed');
                    }}
                >
                    Dismiss
                </button>
                {approval && (
                    <button
                        onClick={() => {
                            if (used.current) return;
                            used.current = true;
                            decide('Approved');
                            approval.run();
                        }}
                    >
                        Approve once
                    </button>
                )}
            </div>
        </section>
    );
}

const { registry } = defineRegistry(catalog, {
    components: {
        Financial: ({ props }) => <Financial {...props} />,
        Choice: ({ props }) => <Choice {...props} />,
        Approval: ApprovalCard,
    },
});

export function BooksCard({ card, ...interaction }: Interaction & { card: Card | { type: 'Approval' } }) {
    const { type, ...values } = card;
    const props = type === 'Approval' ? {} : values;
    return (
        <InteractionContext.Provider value={interaction}>
            <JSONUIProvider registry={registry}>
                <Renderer registry={registry} spec={{ root: 'card', elements: { card: { type, props } } }} />
            </JSONUIProvider>
        </InteractionContext.Provider>
    );
}
