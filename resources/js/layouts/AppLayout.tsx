import { useEffect } from 'react';
import type { ReactNode } from 'react';
import { usePage } from '@inertiajs/react';
import { AppSidebar } from '@/components/AppSidebar';
import { AppErrorBoundary } from '@/components/error/AppErrorBoundary';
import { useToast } from '@/components/ui/Toast';
import type { SharedProps } from '@/types/books';

export interface AppLayoutProps {
    children: ReactNode;
    title?: string;
    internalScroll?: boolean;
}

export function AppLayout({ children, internalScroll }: AppLayoutProps) {
    const { props } = usePage<SharedProps>();
    const { showToast } = useToast();

    useEffect(() => {
        if (props.flash?.success) {
            showToast(props.flash.success, { icon: 'success' });
        } else if (props.flash?.error) {
            showToast(props.flash.error, { icon: 'error' });
        } else if (props.flash?.status) {
            showToast(props.flash.status, { icon: 'info' });
        }
    }, [props.flash?.success, props.flash?.error, props.flash?.status, showToast]);

    return (
        <div className="app-page-bg grid min-h-screen grid-cols-[minmax(0,1fr)] grid-rows-[3.5rem_1fr] lg:grid-cols-[auto_minmax(0,1fr)]">
            <AppSidebar />
            <main className={`min-w-0 flex-1 ${internalScroll ? '' : 'pb-[var(--assistant-space,0px)]'}`}>
                <AppErrorBoundary contextLabel="Workspace">{children}</AppErrorBoundary>
            </main>
        </div>
    );
}
