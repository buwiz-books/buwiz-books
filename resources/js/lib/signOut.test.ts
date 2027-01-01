import { afterEach, expect, it, vi } from 'vitest';
import { signOut } from './signOut';

const post = vi.hoisted(() => vi.fn<(url: string) => void>());
vi.mock('@inertiajs/react', () => ({ router: { post }, usePage: () => ({}) }));

afterEach(() => vi.unstubAllGlobals());

const locked = JSON.stringify({ isLocked: true });
const mine = {
    'books.act.1:1:carinderia:cost.save': '["card-a","card-b"]',
    'books.act.1:1:carinderia:cost.save:card-a': locked,
    'books.act.1:1:carinderia:cost.save:card-b': '{}',
    'books.act.1:1:carwash:shop.save': '["card-c"]',
    'books.act.1:1:carwash:shop.save:card-c': '{}',
};
const others = {
    'books.act.1:12:carinderia:cost.save': '["card-d"]',
    'books.act.1:12:carinderia:cost.save:card-d': locked,
    theme: '"dark"',
};

it('takes the cards of this person off the phone before the request, and nothing else', () => {
    const phone: Record<string, unknown> = { ...mine, ...others };
    Object.defineProperty(phone, 'removeItem', { value: (name: string) => delete phone[name] });
    vi.stubGlobal('localStorage', phone);
    post.mockImplementation((url) => {
        expect(url).toBe('/logout');
        expect({ ...phone }).toEqual(others);
    });
    signOut('1');
    expect(post).toHaveBeenCalledTimes(1);
});

it('signs out when the storage is blocked', () => {
    vi.stubGlobal('localStorage', undefined);
    post.mockReset();
    signOut('1');
    expect(post).toHaveBeenCalledWith('/logout');
});
