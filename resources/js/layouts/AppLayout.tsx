import type { ReactNode } from 'react';
import { usePage } from '@inertiajs/react';
import { AppSidebar } from '@/components/AppSidebar';
import { PracticeLine } from '@/components/PracticeLine';
import { WaitingLine } from '@/components/WaitingLine';
import { AppErrorBoundary } from '@/components/error/AppErrorBoundary';
import { useAtHand } from '@/lib/atHand';
import type { SharedProps } from '@/types/books';

export interface AppLayoutProps {
    children: ReactNode;
    title?: string;
    internalScroll?: boolean;
}

export function AppLayout({ children }: AppLayoutProps) {
    const { workspace } = usePage<SharedProps>().props;
    const { waiting } = useAtHand();
    // A page that fills the screen leaves room for the bar, for the one line of a practice business (2rem) and for the line
    // about questions (2.75rem).
    const abovePage =
        waiting > 0
            ? workspace?.is_practice
                ? '[--above-page:8.25rem]'
                : '[--above-page:6.25rem]'
            : workspace?.is_practice
              ? '[--above-page:5.5rem]'
              : '[--above-page:3.5rem]';
    return (
        <div className="app-page-bg grid min-h-screen grid-cols-[minmax(0,1fr)] grid-rows-[3.5rem_1fr] lg:grid-cols-[auto_minmax(0,1fr)]">
            <AppSidebar />
            <main className={`min-w-0 flex-1 ${abovePage}`}>
                <PracticeLine />
                <WaitingLine waiting={waiting} />
                <AppErrorBoundary contextLabel="Workspace">{children}</AppErrorBoundary>
            </main>
        </div>
    );
}
