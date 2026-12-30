import { Link, router } from '@inertiajs/react';
import { ArrowUpRight, Check, Copy, Loader2, Send, Trash2 } from 'lucide-react';
import { useState } from 'react';
import { useToast } from '@/components/ui/Toast';
import { getCsrfHeaders } from '@/lib/csrf';
import {
    type AccountComment,
    type AccountItem,
    canManageWorkspace,
    type WorkspaceRole,
    workspacePath,
} from '@/types/books';

const tabs = [
    { key: 'details', label: 'Details' },
    { key: 'comments', label: 'Comments' },
    { key: 'share', label: 'Share' },
] as const;

type SidebarTab = (typeof tabs)[number]['key'];

interface CategoryDetailSidebarProps {
    slug: string;
    category: AccountItem;
    parent: AccountItem | null;
    comments: AccountComment[];
    canComment: boolean;
    currentUserId?: string | number | null;
    workspaceRole?: WorkspaceRole;
}

function formatCommentTimestamp(iso: string): string {
    const d = new Date(iso);
    if (Number.isNaN(d.getTime())) return iso;
    return d.toLocaleDateString('en-US', { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' });
}

export function CategoryDetailSidebar({
    slug,
    category,
    parent,
    comments,
    canComment,
    currentUserId,
    workspaceRole,
}: CategoryDetailSidebarProps) {
    const { showToast } = useToast();
    const [activeTab, setActiveTab] = useState<SidebarTab>('details');
    const [copied, setCopied] = useState(false);

    // Comment composer state
    const [commentBody, setCommentBody] = useState('');
    const [posting, setPosting] = useState(false);
    const [deletingId, setDeletingId] = useState<string | null>(null);
    const [commentError, setCommentError] = useState<string | null>(null);

    const isWorkspaceAdmin = canManageWorkspace(workspaceRole);
    const detailPath = workspacePath(slug, `/accounts/category/${category.id}`);
    const shareUrl = typeof window !== 'undefined' ? `${window.location.origin}${detailPath}` : detailPath;

    const handleCopy = async () => {
        try {
            if (navigator.clipboard?.writeText) {
                await navigator.clipboard.writeText(shareUrl);
            } else {
                const ta = document.createElement('textarea');
                ta.value = shareUrl;
                ta.style.position = 'fixed';
                ta.style.opacity = '0';
                document.body.appendChild(ta);
                ta.select();
                try {
                    if (!document.execCommand('copy')) throw new Error('Copy failed');
                } finally {
                    ta.remove();
                }
            }
            setCopied(true);
            showToast('Category link copied', { icon: 'success' });
            window.setTimeout(() => setCopied(false), 2000);
        } catch {
            showToast('Could not copy link', { icon: 'error' });
        }
    };

    const handlePostComment = async (e: React.FormEvent) => {
        e.preventDefault();
        const trimmed = commentBody.trim();
        if (!trimmed || !canComment || posting) return;
        setCommentError(null);
        setPosting(true);
        try {
            const res = await fetch(workspacePath(slug, `/accounts/${category.id}/comments`), {
                method: 'POST',
                credentials: 'same-origin',
                headers: {
                    Accept: 'application/json',
                    'Content-Type': 'application/json',
                    ...getCsrfHeaders(),
                },
                body: JSON.stringify({ body: trimmed }),
            });
            if (!res.ok) {
                const payload = (await res.json().catch(() => null)) as { message?: string; error?: string } | null;
                throw new Error(payload?.message || payload?.error || `HTTP ${res.status}`);
            }
            setCommentBody('');
            router.reload({ only: ['comments'] });
        } catch (err) {
            setCommentError(err instanceof Error ? err.message : 'Could not post comment.');
        } finally {
            setPosting(false);
        }
    };

    const handleDeleteComment = async (commentId: string) => {
        if (deletingId) return;
        setDeletingId(commentId);
        setCommentError(null);
        try {
            const res = await fetch(workspacePath(slug, `/accounts/${category.id}/comments/${commentId}`), {
                method: 'DELETE',
                credentials: 'same-origin',
                headers: {
                    Accept: 'application/json',
                    ...getCsrfHeaders(),
                },
            });
            if (!res.ok) {
                const payload = (await res.json().catch(() => null)) as { message?: string; error?: string } | null;
                throw new Error(payload?.message || payload?.error || `HTTP ${res.status}`);
            }
            router.reload({ only: ['comments'] });
        } catch (err) {
            setCommentError(err instanceof Error ? err.message : 'Could not delete comment.');
        } finally {
            setDeletingId(null);
        }
    };

    const isActive = category.is_active !== false && category.status !== 'deactivated';

    return (
        <div className="flex h-full w-full flex-col overflow-hidden bg-white lg:rounded-2xl lg:shadow-[0_4px_24px_rgba(0,0,0,0.08)] dark:bg-[#1e293b]">
            <div className="flex shrink-0 gap-1 bg-gradient-to-r from-[#4338ca] to-[#4f46e5] p-2 dark:from-[#312e81] dark:to-[#4f46e5]">
                {tabs.map(({ key, label }) => (
                    <button
                        key={key}
                        type="button"
                        aria-pressed={activeTab === key}
                        data-sidebar-tab={key}
                        onClick={() => setActiveTab(key)}
                        className={`flex h-11 grow cursor-pointer items-center justify-center gap-1 rounded-lg px-1 text-sm font-medium transition-colors ${
                            activeTab === key ? 'bg-white text-indigo-800' : 'text-white hover:bg-white/10'
                        }`}
                    >
                        {label}
                        {key === 'comments' && comments.length > 0 && (
                            <span className="text-xs tabular-nums">({comments.length})</span>
                        )}
                    </button>
                ))}
            </div>

            <div className="flex-1 overflow-y-auto overscroll-contain p-5 wrap-anywhere">
                {activeTab === 'details' && (
                    <div className="flex flex-col items-center pt-3">
                        <div className="mb-4 flex h-16 w-16 items-center justify-center rounded-full bg-indigo-100 text-2xl font-bold text-indigo-600 dark:bg-indigo-950/70 dark:text-indigo-300">
                            {category.name.substring(0, 2).toUpperCase()}
                        </div>
                        <h2 className="text-center text-base font-semibold text-[#1e293b] dark:text-white">
                            {category.name}
                        </h2>
                        <div className="mt-6 w-full space-y-4 text-left">
                            {parent && (
                                <div>
                                    <label className="mb-1 block text-xs font-medium text-[#64748b] dark:text-slate-400">
                                        Parent Category
                                    </label>
                                    <Link
                                        href={workspacePath(slug, `/accounts/category/${parent.id}`)}
                                        className="inline-flex items-center gap-1 text-sm font-medium text-indigo-600 no-underline hover:underline dark:text-indigo-400"
                                    >
                                        {parent.name}
                                        <ArrowUpRight className="h-3.5 w-3.5" />
                                    </Link>
                                </div>
                            )}
                            <div>
                                <label className="mb-1 block text-xs font-medium text-[#64748b] dark:text-slate-400">
                                    Type
                                </label>
                                <div className="text-sm capitalize text-[#1e293b] dark:text-slate-200">
                                    {category.account_type?.replace(/_/g, ' ') || '—'}
                                </div>
                            </div>
                            <div>
                                <label className="mb-1 block text-xs font-medium text-[#64748b] dark:text-slate-400">
                                    Account Number
                                </label>
                                <div className="inline-block rounded bg-slate-50 px-2 py-1 font-mono text-sm text-[#1e293b] dark:bg-slate-800 dark:text-slate-200">
                                    {category.account_number || '—'}
                                </div>
                            </div>
                            {category.description?.trim() && (
                                <div>
                                    <div className="mb-1 text-xs font-medium text-[#64748b] dark:text-slate-400">
                                        Description
                                    </div>
                                    <div className="text-sm leading-relaxed text-[#1e293b] dark:text-slate-300">
                                        {category.description}
                                    </div>
                                </div>
                            )}
                            <div>
                                <label className="mb-1 block text-xs font-medium text-[#64748b] dark:text-slate-400">
                                    Status
                                </label>
                                <div className="flex items-center gap-2">
                                    <span
                                        className={`h-2 w-2 rounded-full ${
                                            isActive ? 'bg-emerald-500' : 'bg-slate-300 dark:bg-slate-600'
                                        }`}
                                    />
                                    <span className="text-sm text-[#1e293b] dark:text-white">
                                        {isActive ? 'Active' : 'Inactive'}
                                    </span>
                                </div>
                            </div>
                        </div>
                    </div>
                )}

                {activeTab === 'comments' && (
                    <div className="flex h-full flex-col gap-3">
                        <div className="flex-1 space-y-2.5 overflow-y-auto">
                            {comments.length === 0 ? (
                                <p className="py-8 text-center text-xs text-slate-400 dark:text-slate-500">
                                    No comments yet on this category.
                                </p>
                            ) : (
                                comments.map((c) => {
                                    const canDelete =
                                        isWorkspaceAdmin ||
                                        (canComment &&
                                            currentUserId != null &&
                                            String(c.user_id) === String(currentUserId));
                                    return (
                                        <div
                                            key={c.id}
                                            className="rounded-xl border border-slate-100 bg-slate-50/70 p-3 dark:border-slate-700/60 dark:bg-slate-800/60"
                                        >
                                            <div className="flex items-start justify-between gap-2">
                                                <div className="min-w-0">
                                                    <p className="truncate text-xs font-semibold text-slate-800 dark:text-slate-100">
                                                        {c.author_name}
                                                    </p>
                                                    <p className="text-[10px] text-slate-400">
                                                        {formatCommentTimestamp(c.created_at)}
                                                    </p>
                                                </div>
                                                {canDelete && (
                                                    <button
                                                        type="button"
                                                        aria-label="Delete comment"
                                                        disabled={deletingId === c.id}
                                                        onClick={() => void handleDeleteComment(c.id)}
                                                        className="cursor-pointer rounded p-1 text-slate-400 hover:bg-rose-50 hover:text-rose-600 dark:hover:text-rose-400 disabled:opacity-50 dark:hover:bg-rose-950/40"
                                                    >
                                                        {deletingId === c.id ? (
                                                            <Loader2 className="h-3.5 w-3.5 animate-spin" />
                                                        ) : (
                                                            <Trash2 className="h-3.5 w-3.5" />
                                                        )}
                                                    </button>
                                                )}
                                            </div>
                                            <p className="mt-1.5 whitespace-pre-wrap text-xs leading-relaxed text-slate-700 dark:text-slate-200">
                                                {c.body}
                                            </p>
                                        </div>
                                    );
                                })
                            )}
                        </div>

                        {commentError && (
                            <p className="rounded-lg bg-rose-50 px-2.5 py-1.5 text-xs text-rose-700 dark:bg-rose-950/40 dark:text-rose-300">
                                {commentError}
                            </p>
                        )}

                        {canComment ? (
                            <form
                                onSubmit={(e) => void handlePostComment(e)}
                                className="space-y-2 border-t border-slate-100 pt-3 dark:border-slate-700/60"
                            >
                                <textarea
                                    aria-label="Category comment"
                                    rows={2}
                                    value={commentBody}
                                    onChange={(e) => setCommentBody(e.target.value)}
                                    placeholder="Add a note on this category…"
                                    maxLength={4000}
                                    className="w-full resize-none rounded-lg border border-slate-200 bg-white px-3 py-2 text-xs text-slate-800 focus:border-indigo-500 focus:outline-none dark:border-slate-700 dark:bg-slate-900 dark:text-slate-100"
                                />
                                <div className="flex justify-end">
                                    <button
                                        type="submit"
                                        disabled={!commentBody.trim() || posting}
                                        className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg bg-indigo-600 px-3 py-1.5 text-xs font-semibold text-white hover:bg-indigo-700 disabled:cursor-not-allowed disabled:opacity-50"
                                    >
                                        {posting ? (
                                            <Loader2 className="h-3.5 w-3.5 animate-spin" />
                                        ) : (
                                            <Send className="h-3.5 w-3.5" />
                                        )}
                                        Comment
                                    </button>
                                </div>
                            </form>
                        ) : (
                            <p className="border-t border-slate-100 pt-2 text-[11px] text-slate-400 dark:border-slate-700/60">
                                Only owners, admins, and accountants can add category comments.
                            </p>
                        )}
                    </div>
                )}

                {activeTab === 'share' && (
                    <div className="space-y-4">
                        <div>
                            <p className="mb-3 text-sm text-slate-600 dark:text-slate-300">
                                Only workspace members can open this category.
                            </p>
                            <div className="flex items-center gap-2">
                                <input
                                    aria-label="Category link"
                                    type="text"
                                    readOnly
                                    value={shareUrl}
                                    data-category-share-url
                                    className="min-w-0 flex-1 truncate rounded-lg border border-[#e2e8f0] bg-[#f8fafc] px-2.5 py-1.5 text-xs text-[#64748b] dark:border-slate-700 dark:bg-slate-800 dark:text-slate-300"
                                />
                                <button
                                    type="button"
                                    onClick={() => void handleCopy()}
                                    data-copy-share-link
                                    className="inline-flex min-h-11 shrink-0 cursor-pointer items-center gap-1 rounded-lg border border-slate-200 bg-white px-2.5 py-1.5 text-xs font-semibold text-slate-700 hover:bg-slate-50 dark:border-slate-700 dark:bg-slate-800 dark:text-slate-200 dark:hover:bg-slate-700"
                                >
                                    {copied ? (
                                        <>
                                            <Check className="h-3.5 w-3.5 text-emerald-600" />
                                            Copied
                                        </>
                                    ) : (
                                        <>
                                            <Copy className="h-3.5 w-3.5" />
                                            Copy link
                                        </>
                                    )}
                                </button>
                            </div>
                        </div>
                    </div>
                )}
            </div>
        </div>
    );
}
