import { Link } from '@inertiajs/react';
import { ArrowUpRight } from 'lucide-react';
import ReactMarkdown from 'react-markdown';
import remarkGfm from 'remark-gfm';
import { workspacePath } from '@/types/books';

const pages = new Set([
    '/',
    '/transactions',
    '/transactions/create',
    '/accounts',
    '/review',
    '/review/transactions',
    '/rules',
    '/reconciliations',
    '/financials',
    '/reports/tax-summary',
    '/reference',
]);
const report = /^\/financials\?tab=(profit-loss|balance-sheet|trial-balance|cash-flow|general-ledger)$/;

export function internalLink(slug: string, href: string) {
    const root = workspacePath(slug);
    const path = href.startsWith(`${root}/`) ? href.slice(root.length) : href;
    if (!pages.has(path) && !report.test(path)) return undefined;
    return path === '/' ? root : workspacePath(slug, path);
}

export function Markdown({ text, slug, navigate }: { text: string; slug: string; navigate: () => void }) {
    return (
        <div className="ba-markdown">
            <ReactMarkdown
                remarkPlugins={[remarkGfm]}
                skipHtml
                disallowedElements={['img', 'input']}
                components={{
                    a: ({ href, children }) => {
                        const path = href && internalLink(slug, href);
                        return path ? (
                            <Link href={path} onClick={navigate}>
                                {children}
                                <ArrowUpRight aria-hidden size={14} className="inline" />
                            </Link>
                        ) : (
                            <>{children}</>
                        );
                    },
                    table: ({ children }) => (
                        <div className="overflow-x-auto">
                            <table>{children}</table>
                        </div>
                    ),
                }}
            >
                {text}
            </ReactMarkdown>
        </div>
    );
}
