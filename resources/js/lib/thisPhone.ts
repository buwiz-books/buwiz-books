import { router } from '@inertiajs/react';
import { heldByThisPhone, send } from '@/lib/knock';
import type { SharedProps } from '@/types/books';

/**
 * Asks the server whether the address that this browser holds is on the list of this person. When it is not, the server
 * takes it off every list, and the browser gives it back. Says whether that is done.
 */
export async function checkThisPhone(userId: string): Promise<boolean> {
    try {
        const held = await heldByThisPhone();
        if (!held) return true;
        const response = await send('POST', '/account/phones/this', userId, { address: held.endpoint });
        if (!response.ok) return false;
        if (((await response.json()) as { is_mine: boolean }).is_mine) return true;
        // A press can have got a fresh address meanwhile.
        const now = await heldByThisPhone();
        return now?.endpoint !== held.endpoint || (await now.unsubscribe());
    } catch {
        return false;
    }
}

/**
 * Decided: the first page that a tab shows a person checks the phone, and nothing at the end of a session does, because a
 * session ends in many ways and each of them leads to a page. The price is one request on a phone that gets knocks, and
 * that the person before is still asked there until somebody else has opened a page.
 */
export function watchWhoHasThisPhone(): () => void {
    let checked: string | undefined;
    return router.on('navigate', ({ detail: { page } }) => {
        const userId = (page.props as Partial<SharedProps>).auth?.user?.id;
        if (userId === checked) return;
        checked = userId;
        if (!userId) return;
        void checkThisPhone(userId).then((isDone) => {
            // The next page tries again.
            if (!isDone && checked === userId) checked = undefined;
        });
    });
}
