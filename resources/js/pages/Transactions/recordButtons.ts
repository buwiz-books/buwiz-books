import type * as JsxRuntime from 'react/jsx-dev-runtime';

interface Button {
    disabled?: boolean;
    onClick?: () => void;
}

const buttons = new Map<string, Button>();

function textOf(node: unknown): string {
    if (Array.isArray(node)) return node.map(textOf).join('');
    return typeof node === 'string' ? node.trim() : '';
}

/** Keeps the buttons that a page renders, so that a test without a browser can press them. */
export function recordButtons(runtime: typeof JsxRuntime): typeof JsxRuntime {
    return {
        ...runtime,
        jsxDEV: (type, props, ...rest) => {
            if (type === 'button') {
                const button = props as Button & { children?: unknown };
                buttons.set(textOf(button.children), button);
            }
            return runtime.jsxDEV(type, props, ...rest);
        },
    };
}

export function press(name: string) {
    const button = buttons.get(name);
    if (!button?.onClick || button.disabled) throw new Error(`The button "${name}" cannot be pressed.`);
    button.onClick();
}
