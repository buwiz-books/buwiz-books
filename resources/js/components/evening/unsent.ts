import { isEmptyEvening } from '@/components/evening/Boxes';
import { cardsOf, type Kept } from '@/lib/act';
import { phoneStorage, tabStorage } from '@/lib/phoneStorage';

const IS_OF_THE_EVENING = /:day\.(close|fix|rest):/;

/**
 * Whether this phone holds a day of this person that is not saved, in whatever business: words, numbers, or a save without
 * an answer. Only the tab itself knows the numbers that are typed in another tab.
 */
export function hasUnsavedDay(userId: string | undefined): boolean {
    return [phoneStorage, tabStorage].some((storage) =>
        storage
            .names(cardsOf(userId))
            .filter((name) => IS_OF_THE_EVENING.test(name))
            .some((name) => {
                const kept = storage.get<Kept>(name);
                return kept !== null && (kept.isLocked || kept.words !== undefined || !isEmptyEvening(kept.blanks));
            }),
    );
}
