import { useEffect } from 'react';
import type { ReactNode } from 'react';
import { usePage } from '@inertiajs/react';
import { AppSidebar } from '@/components/AppSidebar';
import { AppErrorBoundary } from '@/components/error/AppErrorBoundary';
import { useToast } from '@/components/ui/Toast';

export interface AppLayoutProps {
    children: ReactNode;
    title?: string;
    internalScroll?: boolean;
}

export function AppLayout({ children }: AppLayoutProps) {
    const { flash } = usePage();
    const { showToast } = useToast();

    useEffect(() => {
        if (flash.success) {
            showToast(flash.success, { icon: 'success' });
        } else if (flash.error) {
            showToast(flash.error, { icon: 'error' });
        } else if (flash.status) {
            showToast(flash.status, { icon: 'info' });
        }
    }, [flash.success, flash.error, flash.status, showToast]);

    return (
        <div className="app-page-bg grid min-h-screen grid-cols-[minmax(0,1fr)] grid-rows-[3.5rem_1fr] lg:grid-cols-[auto_minmax(0,1fr)]">
            <AppSidebar />
            <main className="min-w-0 flex-1">
                <AppErrorBoundary contextLabel="Workspace">{children}</AppErrorBoundary>
            </main>
        </div>
    );
}
