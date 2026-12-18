import { createContext, useContext, useId, useRef, useState } from 'react';
import { defineCatalog } from '@json-render/core';
import { defineRegistry, JSONUIProvider, Renderer } from '@json-render/react';
import { schema } from '@json-render/react/schema';
import { z } from 'zod';
import { ShieldCheck, ListChecks, ReceiptText } from 'lucide-react';
import { choice, financial, type Card } from './catalog';
import { metric, type Metric, type ServerReview, sourcePath } from './activity';
import { Link } from '@inertiajs/react';
import { formatMoney } from '@/lib/money';
import type { Snapshot } from './api';

const catalog = defineCatalog(schema, {
    components: {
        Metric: { props: z.strictObject({ result: metric }), description: 'Books activity from a typed read only' },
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
    source?: { slug: string; navigate: () => void };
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

const permissions = {
    draft_journals: 'Draft journals',
    post_journals: 'Post journals',
    reconcile: 'Reconcile',
    manage_settings: 'Manage settings',
    manage_coa: 'Manage chart of accounts',
    manage_migration: 'Manage migration',
};

// Only v2 Books responses can reach this component, never a model-authored card.
export function ReviewCard({
    review,
    respond,
    dismiss,
}: {
    review: ServerReview;
    respond: (decision: 'approve' | 'revoke') => void;
    dismiss: () => void;
}) {
    const title = useId();
    const account = review.operation === 'ledger.account_activity';
    const filter = account
        ? review.filter.status === 'posted'
            ? 'Posted entries'
            : 'Draft entries'
        : review.filter.include_children
          ? 'Includes subcategories'
          : 'This category only';
    const expiry = new Date(review.expires_at);
    return (
        <section className="ba-card ba-review" aria-labelledby={title}>
            <h3 id={title}>
                <ShieldCheck size={18} aria-hidden />
                {account ? 'Read account activity?' : 'Read category activity?'}
            </h3>
            <p className="ba-note">
                If you approve, Books will read this activity once and show it here. No records will change.
            </p>
            <dl>
                <div>
                    <dt>{account ? 'Account' : 'Category'}</dt>
                    <dd>
                        <bdi>{review.record.label}</bdi>
                        {review.record.detail && (
                            <small className="block">
                                <bdi>{review.record.detail}</bdi>
                            </small>
                        )}
                    </dd>
                </div>
                <div>
                    <dt>Period</dt>
                    <dd>
                        {review.ranges.map(({ from, to }, i) => (
                            <span className="block" key={i}>
                                <time className="whitespace-nowrap">{from}</time>
                                {from !== to && (
                                    <>
                                        {' '}
                                        – <time className="whitespace-nowrap">{to}</time>
                                    </>
                                )}
                            </span>
                        ))}
                    </dd>
                </div>
                <div>
                    <dt>Filter</dt>
                    <dd>{filter}</dd>
                </div>
                <div>
                    <dt>Permission</dt>
                    <dd>{permissions[review.permission]}</dd>
                </div>
                <div>
                    <dt>Expires</dt>
                    <dd>
                        <time dateTime={review.expires_at}>
                            {expiry.toLocaleTimeString(undefined, {
                                hour: 'numeric',
                                minute: '2-digit',
                                second: '2-digit',
                                timeZoneName: 'short',
                            })}
                        </time>
                    </dd>
                </div>
            </dl>
            <div className="ba-actions">
                <button type="button" onClick={dismiss}>
                    Dismiss
                </button>
                <button type="button" onClick={() => respond('revoke')}>
                    Deny
                </button>
                <button type="button" onClick={() => respond('approve')}>
                    Approve
                </button>
            </div>
        </section>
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

function MetricCard({ result }: { result: Metric }) {
    const source = useContext(InteractionContext)?.source;
    if (!source) return null;
    const { slug, navigate } = source;
    const value = (amount: string) => formatMoney(amount, result.currency);
    const ledger = result.operation === 'ledger.account_activity';
    return (
        <section className="ba-card ba-metric">
            <h3>
                <ReceiptText size={18} />
                {result.record.label}
            </h3>
            <p className="ba-note">
                {ledger
                    ? `${result.filter.status} · Ledger`
                    : result.filter.include_children
                      ? 'Posted · Includes children'
                      : 'Posted · This category only'}{' '}
                · {result.currency}
            </p>
            {result.metrics.map((m, i) => (
                <div key={m.from} className="mb-2">
                    <div className="flex flex-wrap justify-between gap-x-3">
                        <span>
                            {m.from}
                            {m.to !== m.from && ` – ${m.to}`}
                        </span>
                        <Link href={sourcePath(slug, result, i)} onClick={navigate}>
                            Open {ledger ? 'Ledger' : 'category'}
                        </Link>
                    </div>
                    {m.count === 0 ? (
                        <>
                            <p className="ba-note">No matching journals.</p>
                            {'opening' in m && (
                                <dl>
                                    <div>
                                        <dt>Posted opening</dt>
                                        <dd>{value(m.opening)}</dd>
                                    </div>
                                    <div>
                                        <dt>Posted closing</dt>
                                        <dd>{value(m.closing)}</dd>
                                    </div>
                                </dl>
                            )}
                        </>
                    ) : (
                        <>
                            <p className="my-1 text-lg font-semibold tabular-nums">
                                {value(m.net)}{' '}
                                <span className="text-xs font-normal">{ledger ? 'Net change' : 'Category total'}</span>
                            </p>
                            {'debit' in m && (
                                <dl>
                                    <div>
                                        <dt>Debit</dt>
                                        <dd>{value(m.debit)}</dd>
                                    </div>
                                    <div>
                                        <dt>Credit</dt>
                                        <dd>{value(m.credit)}</dd>
                                    </div>
                                    <div>
                                        <dt>Posted opening</dt>
                                        <dd>{value(m.opening)}</dd>
                                    </div>
                                    <div>
                                        <dt>Posted closing</dt>
                                        <dd>{value(m.closing)}</dd>
                                    </div>
                                </dl>
                            )}
                            <details>
                                <summary className="cursor-pointer">
                                    {m.count} {m.count === 1 ? 'journal' : 'journals'}
                                </summary>
                                {m.journals.map((j, k) => (
                                    <Link
                                        key={j.id}
                                        href={sourcePath(slug, result, i, k)}
                                        onClick={navigate}
                                        className="flex justify-between gap-2 py-1"
                                        onSuccess={() => {
                                            requestAnimationFrame(() => {
                                                const row = document.querySelector<HTMLElement>(
                                                    `[data-journal-ref="${j.id}"]`,
                                                );
                                                row?.scrollIntoView({ block: 'center' });
                                                row?.focus({ preventScroll: true });
                                            });
                                        }}
                                    >
                                        {j.number}
                                        <span>{j.date}</span>
                                    </Link>
                                ))}
                                {m.omitted > 0 && <small>{m.omitted} more on the source page</small>}
                            </details>
                        </>
                    )}
                </div>
            ))}
            <small className="ba-note">Books · As of {new Date(result.as_of).toLocaleString()}</small>
        </section>
    );
}

const { registry } = defineRegistry(catalog, {
    components: {
        Metric: ({ props }) => <MetricCard {...props} />,
        Financial: ({ props }) => <Financial {...props} />,
        Choice: ({ props }) => <Choice {...props} />,
        Approval: ApprovalCard,
    },
});

export function BooksCard({
    card,
    ...interaction
}: Interaction & { card: Card | { type: 'Approval' } | { type: 'Metric'; result: Metric } }) {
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
