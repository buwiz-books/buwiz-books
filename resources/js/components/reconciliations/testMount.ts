import type { ReactElement, ReactNode } from 'react';

type Element = ReactElement<Record<string, unknown>>;
type Component = (props: Record<string, unknown>) => ReactNode;
type Deps = readonly unknown[];

interface Slot {
    value?: unknown;
    set?: (update: unknown) => void;
    deps?: Deps;
    ran?: boolean;
    cleanup?: (() => void) | void;
}

let slots: Slot[] = [];
let nextSlot = 0;
let effects: Array<() => void> = [];
let isStale = false;
let lastId = 0;

const slot = () => (slots[nextSlot++] ??= {});

function depsChanged(own: Slot, deps?: Deps) {
    const changed = !own.ran || !deps || deps.some((dep, i) => !Object.is(dep, own.deps?.[i]));
    own.ran = true;
    own.deps = deps;
    return changed;
}

function useMemo(compute: () => unknown, deps?: Deps) {
    const own = slot();
    if (depsChanged(own, deps)) own.value = compute();
    return own.value;
}

/**
 * Stand-ins for the hooks of React, for `mount`. This test setup has no DOM, and the server renderer runs no effects.
 *
 *     vi.mock('react', async (original) => ({
 *         ...(await original<object>()),
 *         ...(await import('./testMount')).testHooks,
 *     }));
 */
export const testHooks = {
    useState(initial: unknown) {
        const own = slot();
        if (!own.set) {
            own.value = typeof initial === 'function' ? initial() : initial;
            own.set = (update) => {
                const value = typeof update === 'function' ? update(own.value) : update;
                isStale ||= !Object.is(value, own.value);
                own.value = value;
            };
        }
        return [own.value, own.set];
    },
    useRef: (initial: unknown) => useMemo(() => ({ current: initial }), []),
    useMemo,
    useId: () => useMemo(() => `id-${++lastId}`, []),
    useCallback: (callback: unknown, deps?: Deps) => useMemo(() => callback, deps),
    useEffect(effect: () => (() => void) | void, deps?: Deps) {
        const own = slot();
        if (!depsChanged(own, deps)) return;
        effects.push(() => {
            own.cleanup?.();
            own.cleanup = effect();
        });
    },
    useSyncExternalStore(subscribe: (tell: () => void) => () => void, read: () => unknown) {
        const [value, set] = testHooks.useState(read) as [unknown, (next: unknown) => void];
        testHooks.useEffect(() => subscribe(() => set(read())), []);
        return value;
    },
};

/** What an element with a `ref` can do here. */
interface Stand {
    tag: string;
    role: unknown;
    parentElement: Stand | null;
    children: Stand[];
    focus: () => void;
    querySelector: (wanted: string) => Stand | null;
    matches: (wanted: string) => boolean;
    closest: (wanted: string) => Stand | null;
}

/**
 * Runs `root` and the function components in it. Elements of other kinds count as plain tags.
 *
 * With `onFocus` each tag with a `ref` gets a stand-in of its element, and `onFocus` hears the props of the one that gets
 * the focus. `active` is the element that has it, for `document.activeElement`.
 */
export function mount(root: Element, onFocus?: (props: Record<string, unknown>) => void) {
    let instances = new Map<string, Slot[]>();
    let tags: Element[] = [];
    let nodes = new Map<Record<string, unknown>, Stand>();
    /** An element stays the same one from drawing to drawing. */
    let stands = new Map<string, Stand>();
    let active: Stand | null = null;
    let text = '';
    type Ref = ((element: object | null) => void) | { current: unknown };
    let refs = new Map<string, Ref>();
    let found = new Map<string, [Ref, Record<string, unknown>]>();
    const give = (ref: Ref, element: object | null) => {
        if (typeof ref === 'function') ref(element);
        else ref.current = element;
    };
    const connect = () => {
        const before = refs;
        refs = new Map([...found].map(([id, [ref]]) => [id, ref]));
        for (const [id, ref] of before) if (refs.get(id) !== ref) give(ref, null);
        for (const [id, [ref, props]] of found)
            if (before.get(id) !== ref || typeof ref !== 'function') give(ref, nodes.get(props)!);
    };

    const standFor = ({ type, props }: Element, path: string, parentElement: Stand | null): Stand => {
        const tag = type as string;
        const below = (stand: Stand): Stand[] => stand.children.flatMap((child) => [child, ...below(child)]);
        const stand = stands.get(path) ?? ({} as Stand);
        Object.assign(stand, {
            tag,
            role: props.role,
            parentElement,
            children: [],
            focus: () => {
                active = stand;
                onFocus?.(props);
            },
            querySelector: (wanted) => below(stand).find((one) => one.matches(wanted)) ?? null,
            matches: (wanted) =>
                wanted.split(', ').some((one) => one === tag || one === `[role="${props.role as string}"]`),
            closest: (wanted) => (stand.matches(wanted) ? stand : (parentElement?.closest(wanted) ?? null)),
        } satisfies Stand);
        parentElement?.children.push(stand);
        nodes.set(props, stand);
        drawn.set(path, stand);
        return stand;
    };
    let drawn = new Map<string, Stand>();

    const visit = (node: ReactNode, path: string, live: Map<string, Slot[]>, parent: Stand | null = null) => {
        if (Array.isArray(node)) {
            node.forEach((child: ReactNode, i) =>
                visit(child, `${path}.${(child as Element | null)?.key ?? i}`, live, parent),
            );
        } else if (typeof node === 'string' || typeof node === 'number') {
            text += node;
        } else if (node && typeof node === 'object' && 'props' in node) {
            const { type, props, key } = node as Element;
            if (typeof type === 'function') {
                const id = `${path}/${type.name}${key ?? ''}`;
                slots = instances.get(id) ?? [];
                nextSlot = 0;
                live.set(id, slots);
                visit((type as Component)(props), id, live, parent);
            } else {
                tags.push(node as Element);
                const own = `${path}/${String(type)}${key ?? ''}`;
                if (onFocus && props.ref) found.set(own, [props.ref as Ref, props]);
                visit(props.children as ReactNode, own, live, standFor(node as Element, own, parent));
            }
        }
    };

    const update = () => {
        for (let round = 0; isStale; round++) {
            if (round === 50) throw new Error('The component does not settle');
            isStale = false;
            tags = [];
            nodes = new Map();
            drawn = new Map();
            text = '';
            effects = [];
            found = new Map();
            const live = new Map<string, Slot[]>();
            visit(root, '', live);
            for (const [id, gone] of instances) if (!live.has(id)) gone.forEach((own) => own.cleanup?.());
            instances = live;
            stands = drawn;
            if (active && ![...stands.values()].includes(active)) active = null;
            if (onFocus) connect();
            effects.forEach((run) => run());
        }
    };

    const rerender = (next: Element) => {
        root = next;
        isStale = true;
        update();
    };
    rerender(root);

    const find = (matches: (props: Record<string, unknown>) => boolean) => {
        update();
        const tag = tags.find(({ props }) => matches(props));
        if (!tag) throw new Error(`Not on the page: ${matches.toString()}`);
        return tag.props;
    };
    const labelOf = (node: ReactNode): string => {
        if (Array.isArray(node)) return node.map(labelOf).join('');
        if (node && typeof node === 'object' && 'props' in node)
            return labelOf((node as Element).props.children as ReactNode);
        return typeof node === 'string' ? node : '';
    };
    const act = (handler: unknown, event?: unknown) => {
        (handler as (event: unknown) => void)(event);
        update();
    };

    return {
        rerender,
        find,
        text: () => {
            update();
            return text;
        },
        active: () => active,
        hasFocus: (id: string) => active !== null && active === nodes.get(find((props) => props.id === id)),
        /** The person goes to this field, or away from every field. */
        enter: (id?: string) => void (active = id ? nodes.get(find((props) => props.id === id))! : null),
        change: (id: string, value: string) => act(find((props) => props.id === id).onChange, { target: { value } }),
        click: (label: string) => {
            active = null;
            act(find((props) => 'onClick' in props && labelOf(props.children as ReactNode).trim() === label).onClick, {
                preventDefault: () => {},
            });
        },
    };
}
