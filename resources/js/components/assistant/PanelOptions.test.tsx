import { createElement, createRef } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { describe, expect, it } from 'vitest';
import { PanelOptions } from './PanelOptions';

const option = (label: string) => ({ label, hint: 'Workspace', run: () => {} });

function render(options: ReturnType<typeof option>[], position: number) {
    return renderToStaticMarkup(
        createElement(PanelOptions, {
            input: createRef<HTMLInputElement>(),
            label: 'Find a command',
            list: 'Commands',
            placeholder: 'Find a command',
            filter: '',
            options,
            position,
            setFilter: () => {},
            setPosition: () => {},
            close: null,
        }),
    );
}

describe('Command and context list', () => {
    it('names the option that Enter runs to a screen reader', () => {
        const html = render([option('Open Ledger'), option('New transaction'), option('New thread')], 1);
        const input = /<input[^>]*>/.exec(html)?.[0] ?? '';
        const rows = html.match(/<button[^>]*role="option"[^>]*>/g) ?? [];
        const list = /<div[^>]*role="listbox"[^>]*>/.exec(html)?.[0] ?? '';
        expect(input).toContain('role="combobox"');
        expect(input).toContain('aria-activedescendant="ba-option-1"');
        expect(list).toContain(`id="${/aria-controls="([^"]+)"/.exec(input)?.[1]}"`);
        expect(list).toContain('aria-label="Commands"');
        expect(rows).toHaveLength(3);
        expect(rows.map((row) => row.includes('aria-selected="true"'))).toEqual([false, true, false]);
        expect(rows[1]).toContain('id="ba-option-1"');
    });

    it('names no option when nothing matches', () => {
        const html = render([], 0);
        expect(html).not.toContain('aria-activedescendant');
        expect(html).toContain('No matches');
    });
});
