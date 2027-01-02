import { router } from '@inertiajs/react';
import { alone, giveBack, heldByThisPhone, send } from '@/lib/knock';
import type { SharedProps } from '@/types/books';

/**
 * Asks the server whether the address that this browser holds is on the list of this person. When it is not, the server
 * takes it off every list, and the browser gives it back. Says whether that is done.
 */
export function checkThisPhone(userId: string): Promise<boolean> {
    return alone(async () => {
        const asked = await heldByThisPhone();
        if (!asked) return true;
        const response = await send('POST', '/account/phones/this', userId, { address: asked.endpoint });
        if (!response.ok) return false;
        if (((await response.json()) as { is_mine: boolean }).is_mine) return true;
        // A tab of a browser without locks can have got another address meanwhile.
        return giveBack(({ endpoint }) => endpoint === asked.endpoint);
    }).catch(() => false);
}

/**
 * Decided: the first page that a tab shows a person checks the phone, and nothing at the end of a session does, because a
 * session ends in many ways and each of them leads to a page. The price is one request on a phone that gets knocks, and
 * that the person before is still asked there until somebody else has opened a page.
 */
export function watchWhoHasThisPhone(): () => void {
    let checked: string | undefined;
    // Another tab can have added the phone, and a Sign out here names the address that this tab saw last.
    const look = () => void (document.visibilityState === 'visible' && heldByThisPhone().catch(() => null));
    document.addEventListener('visibilitychange', look);
    const stop = router.on('navigate', ({ detail: { page } }) => {
        const userId = (page.props as Partial<SharedProps>).auth?.user?.id;
        if (userId === checked) return;
        checked = userId;
        if (!userId) return;
        void checkThisPhone(userId).then((isDone) => {
            // The next page tries again.
            if (!isDone && checked === userId) checked = undefined;
        });
    });
    return () => {
        stop();
        document.removeEventListener('visibilitychange', look);
    };
}
