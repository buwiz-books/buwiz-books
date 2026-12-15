import { renderToStaticMarkup } from 'react-dom/server';
import { describe, it, expect } from 'vitest';
import { internalLink, Markdown } from './Markdown';

describe('Books reply links', () => {
    it('only visits known workspace pages and report tabs', () => {
        expect(internalLink('here', '/transactions')).toBe('/w/here/transactions');
        expect(internalLink('here', '/w/here/financials?tab=profit-loss')).toBe('/w/here/financials?tab=profit-loss');
        for (const url of [
            'https://example.com',
            '//elsewhere',
            '/w/other/transactions',
            '/transactions/export.csv',
            '/transactions/../ai',
            '/financials?tab=cash-flow&extra=x',
            'javascript:alert(1)',
        ]) {
            expect(internalLink('here', url)).toBeUndefined();
        }
    });
    it('renders GFM as React nodes without external embeds or raw HTML', () => {
        const html = renderToStaticMarkup(
            <Markdown
                text={
                    '**Totals**\n\n|Line|\n|---|\n|1|\n\n<script>x</script>\n\n![image](https://example.com) [bad](javascript:x)'
                }
                slug="here"
                navigate={() => {}}
            />,
        );
        expect(html).toContain('<strong>Totals</strong>');
        expect(html).toContain('<table>');
        expect(html).not.toMatch(/<script|<img|href=|example.com/);
    });
});
