import { describe, expect, it } from 'vitest';
import { shouldShowCategoryDetailTabBar } from '@/pages/Accounts/categoryDetailTabs';

describe('shouldShowCategoryDetailTabBar', () => {
    it('hides the bottom tab bar when a category has no subcategories', () => {
        expect(shouldShowCategoryDetailTabBar(0)).toBe(false);
    });

    it('keeps the bottom tab bar when subcategories exist', () => {
        expect(shouldShowCategoryDetailTabBar(1)).toBe(true);
        expect(shouldShowCategoryDetailTabBar(3)).toBe(true);
    });
});
