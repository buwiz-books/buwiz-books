import type { ReactNode } from 'react';
import { AppSidebar } from '@/components/AppSidebar';
import { PracticeLine } from '@/components/PracticeLine';
import { AppErrorBoundary } from '@/components/error/AppErrorBoundary';

export interface AppLayoutProps {
    children: ReactNode;
    title?: string;
    internalScroll?: boolean;
}

export function AppLayout({ children }: AppLayoutProps) {
    return (
        <div className="app-page-bg grid min-h-screen grid-cols-[minmax(0,1fr)] grid-rows-[3.5rem_1fr] lg:grid-cols-[auto_minmax(0,1fr)]">
            <AppSidebar />
            <main className="min-w-0 flex-1">
                <PracticeLine />
                <AppErrorBoundary contextLabel="Workspace">{children}</AppErrorBoundary>
            </main>
        </div>
    );
}
