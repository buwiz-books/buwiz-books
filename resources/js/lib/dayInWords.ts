/** "2027-01-18" as "Monday, January 18, 2027", in the language of the page. */
export function dayInWords(day: string, locale: string | undefined, style: 'full' | 'long' = 'full'): string {
    return new Intl.DateTimeFormat(locale ?? 'en', { dateStyle: style, timeZone: 'UTC' }).format(new Date(day));
}
