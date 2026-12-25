import { Head, Link, usePage } from '@inertiajs/react';
import { workspacePath, type SharedProps } from '@/types/books';

interface Props {
    error: {
        status: number;
        message: string;
    };
}

export default function Error({ error }: Props) {
    const page = usePage<SharedProps>();
    const { auth, workspace, workspaces } = page.props;
    const signedIn = Boolean(auth?.user);
    const urlSlug = page.url.match(/^\/w\/([^/]+)/)?.[1];
    const targetWorkspace = workspace ?? workspaces?.find((item) => item.slug === urlSlug);
    const href = targetWorkspace?.slug ? workspacePath(targetWorkspace.slug) : signedIn ? '/home' : '/login';
    const label = targetWorkspace?.slug ? 'Back to Books home' : signedIn ? 'Back to home' : 'Go to sign in';

    return (
        <div className="flex min-h-screen items-center justify-center bg-white px-6 text-[#1b1b18]">
            <Head title={`${error.status} — Books`} />
            <main className="flex flex-col items-center gap-5 text-center">
                <div className="flex items-center gap-4 text-[#706f6c]">
                    <span className="border-r border-[#1b1b18]/10 pr-4 text-lg font-medium text-[#1b1b18]">
                        {error.status}
                    </span>
                    <p className="text-sm">{error.message}</p>
                </div>
                <Link
                    href={href}
                    className="rounded-lg bg-emerald-700 px-4 py-2 text-sm font-semibold text-white transition hover:bg-emerald-800 focus:outline-none focus-visible:ring-2 focus-visible:ring-emerald-600 focus-visible:ring-offset-2"
                >
                    {label}
                </Link>
            </main>
        </div>
    );
}
