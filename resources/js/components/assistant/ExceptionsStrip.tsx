import { Link } from '@inertiajs/react';
import { AlertTriangle, ArrowRight } from 'lucide-react';
import { useEffect, useState } from 'react';
import { workspacePath } from '@/types/books';
import { fetchExceptionsOverview, type ExceptionGroup, type ExceptionsOverview } from './persistence';

interface StripEntry {
    key: string;
    title: string;
    group: ExceptionGroup;
}

export function exceptionReviewHref(slug: string, group: Pick<ExceptionGroup, 'source_id' | 'review_path'>): string {
    const path =
        group.review_path === '/review'
            ? `/review?proposal_id=${encodeURIComponent(group.source_id)}`
            : group.review_path;
    return workspacePath(slug, path);
}

export function selectTopExceptions(overview: ExceptionsOverview, maxItems = 3): StripEntry[] {
    const bySource = new Map<string, StripEntry>();
    for (const report of overview.reports) {
        if (report.total_count <= 0) continue;
        for (const group of report.groups) {
            const existing = bySource.get(group.source_id);
            if (existing) {
                const seenIds = new Set(existing.group.items.map((item) => item.id));
                const mergedItems = [...existing.group.items, ...group.items.filter((item) => !seenIds.has(item.id))];
                existing.title = `${existing.title} · ${report.title}`;
                existing.group = {
                    ...existing.group,
                    // A list can be shorter than its count. This many items are certain.
                    item_count: Math.max(existing.group.item_count, group.item_count, mergedItems.length),
                    items: mergedItems,
                };
                continue;
            }
            if (bySource.size >= maxItems) continue;
            bySource.set(group.source_id, {
                key: group.source_id,
                title: report.title,
                group: { ...group, items: [...group.items] },
            });
        }
    }
    return [...bySource.values()];
}

export function ExceptionsStrip({ slug, enabled }: { slug: string; enabled: boolean }) {
    const [overview, setOverview] = useState<ExceptionsOverview | 'failed' | null>(null);

    useEffect(() => {
        if (!enabled || !slug) {
            setOverview(null);
            return;
        }
        let cancelled = false;
        void fetchExceptionsOverview(slug)
            .then((data) => {
                if (!cancelled) setOverview(data);
            })
            .catch(() => {
                if (!cancelled) setOverview('failed');
            });
        return () => {
            cancelled = true;
        };
    }, [enabled, slug]);

    return <ExceptionsStripView slug={slug} overview={overview} />;
}

export function ExceptionsStripView({
    slug,
    overview,
}: {
    slug: string;
    overview: ExceptionsOverview | 'failed' | null;
}) {
    if (overview === 'failed')
        return (
            <p role="status" className="mb-6 text-xs text-slate-600 dark:text-slate-400">
                Could not check for items to review.
            </p>
        );
    if (!overview || overview.total_count <= 0) return null;
    const entries = selectTopExceptions(overview, 3);
    if (entries.length === 0) return null;

    return (
        <section
            aria-label="Books exceptions needing review"
            data-testid="books-exceptions-strip"
            className="mb-6 rounded-2xl border border-amber-200/80 bg-amber-50/70 p-4 shadow-xs dark:border-amber-800/60 dark:bg-amber-950/25"
        >
            <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-2">
                    <AlertTriangle className="h-4 w-4 shrink-0 text-amber-600 dark:text-amber-400" />
                    <h2 className="text-sm font-semibold text-slate-900 dark:text-white">Needs review</h2>
                    <span className="rounded-full bg-amber-200/80 px-2 py-0.5 text-[11px] font-semibold text-amber-900 dark:bg-amber-900/60 dark:text-amber-200">
                        {overview.total_count} open
                    </span>
                </div>
                <span className="text-[11px] text-slate-600 dark:text-slate-400">
                    Grouped by source · live Books counts
                </span>
            </div>

            <div className="grid grid-cols-1 gap-2.5 md:grid-cols-3">
                {entries.map((entry) => (
                    <div
                        key={entry.key}
                        className="flex min-w-0 flex-col justify-between gap-2 rounded-xl border border-amber-200/70 bg-white/90 p-3 dark:border-slate-700/70 dark:bg-slate-900/70"
                    >
                        <div className="min-w-0">
                            <div className="flex items-center justify-between gap-2">
                                <span className="truncate text-xs font-semibold text-slate-900 dark:text-white">
                                    {entry.title}
                                </span>
                                <span className="shrink-0 rounded-full bg-slate-100 px-1.5 py-0.5 text-[11px] font-semibold text-slate-700 dark:bg-slate-800 dark:text-slate-200">
                                    {entry.group.item_count}
                                </span>
                            </div>
                            <p className="mt-1 truncate font-mono text-[11px] text-slate-500 dark:text-slate-400">
                                Source {entry.group.source_id.slice(0, 8)}
                                {entry.group.items[0] ? ` · ${entry.group.items[0].label}` : ''}
                            </p>
                        </div>
                        <div className="flex items-center justify-end">
                            <Link
                                href={exceptionReviewHref(slug, entry.group)}
                                className="inline-flex items-center gap-1 text-xs font-semibold text-[var(--color-app-header-teal)] hover:underline"
                            >
                                Review
                                <ArrowRight className="h-3.5 w-3.5" />
                            </Link>
                        </div>
                    </div>
                ))}
            </div>
        </section>
    );
}
