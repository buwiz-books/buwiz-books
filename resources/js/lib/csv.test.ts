import { describe, expect, it } from 'vitest';
import { parseCsv, readCsvText } from './csv';

const utf8 = new TextEncoder().encode('Date,Party\n2026-12-01,Peña Trading');

describe('CSV files', () => {
    it('reads the same text from UTF-8, UTF-8 with a mark, and Windows-1252', async () => {
        const windows1252 = Uint8Array.from('Date,Party\n2026-12-01,Pe\u00F1a Trading', (ch) => ch.charCodeAt(0));
        const withMark = new Uint8Array([0xef, 0xbb, 0xbf, ...utf8]);
        expect(windows1252).toHaveLength(utf8.length - 1);
        for (const bytes of [utf8, withMark, windows1252]) {
            expect(parseCsv(await readCsvText(new Blob([bytes])))).toEqual({
                headers: ['Date', 'Party'],
                rows: [{ Date: '2026-12-01', Party: 'Peña Trading' }],
            });
        }
    });

    it('names the first column of a file that starts with the mark', () => {
        expect(parseCsv('\uFEFFDate,Entry #\n2026-12-01,JE-1').headers).toEqual(['Date', 'Entry #']);
    });
});
