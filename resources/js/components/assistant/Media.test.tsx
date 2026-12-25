import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { prepareImages, Voice } from './Media';

afterEach(() => vi.unstubAllGlobals());

describe('Attached pictures', () => {
    it('prepares one picture at a time and keeps their order', async () => {
        const files = ['a', 'b', 'c'].map((name) => ({ name }) as File);
        let running = 0,
            most = 0;
        const images = await prepareImages(files, async ({ name }) => {
            most = Math.max(most, ++running);
            await Promise.resolve();
            running--;
            return name;
        });
        expect(images).toEqual(['a', 'b', 'c']);
        expect(most).toBe(1);
    });
});

describe('Live voice panel', () => {
    it('starts with automatic sending off', () => {
        vi.stubGlobal('window', { isSecureContext: true, SpeechRecognition: class {} });
        const html = renderToStaticMarkup(createElement(Voice, { live: true, accept: () => {}, close: () => {} }));
        expect(html).toMatch(/<input type="checkbox"[^>]*data-testid="voice-conversation-autosend"/);
        expect(html).not.toContain('checked');
        expect(html).toContain('Review the text before sending');
    });
});
