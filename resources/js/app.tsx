import '../css/app.css';
import '../css/auth.css';
import { createInertiaApp, router } from '@inertiajs/react';
import { AssistantLayout } from '@/components/assistant/AssistantLayout';
import { AppErrorBoundary } from '@/components/error/AppErrorBoundary';
import { SidebarProvider } from '@/components/SidebarContext';
import { ThemeProvider } from '@/components/ThemeContext';
import { ToastProvider } from '@/components/ui/Toast';
import { FlashToasts } from '@/layouts/FlashToasts';
import { watchWhoIsShown } from '@/lib/mayKeep';
import { initWorkspaceEcho } from '@/lib/realtime';
import { registerServiceWorker } from '@/lib/serviceWorker';
import { watchWhoHasThisPhone } from '@/lib/thisPhone';

initWorkspaceEcho();
registerServiceWorker();
if (typeof document !== 'undefined') {
    watchWhoIsShown();
    watchWhoHasThisPhone();
}

void createInertiaApp({
    layout: () => [FlashToasts, AssistantLayout],
    serverHead: true,
    progress: {
        color: '#2a9d8f',
    },
    withApp: (app) => (
        <AppErrorBoundary contextLabel="Books">
            <ThemeProvider>
                <SidebarProvider>
                    <ToastProvider>{app}</ToastProvider>
                </SidebarProvider>
            </ThemeProvider>
        </AppErrorBoundary>
    ),
});

if (import.meta.env.DEV && typeof document !== 'undefined') {
    document.addEventListener('laravel:restarted', (event) => {
        event.preventDefault();
        router.reload();
    });
}
