import { useEffect } from 'react';
import type { ReactNode } from 'react';
import { usePage } from '@inertiajs/react';
import { useToast } from '@/components/ui/Toast';
import { watchForNoInternet } from '@/lib/noInternet';

/** Shows what the server flashes, and that there is no internet, whatever page the browser is sent to. */
export function FlashToasts({ children }: { children: ReactNode }) {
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

    useEffect(() => watchForNoInternet((text) => showToast(text, { icon: 'error' })), [showToast]);

    return children;
}
