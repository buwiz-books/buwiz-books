/** Signs that nobody sees, as the door leaves them out. */
const UNSEEN =
    /\u{034F}|[\u{FE00}-\u{FE0F}]|[\u{E0100}-\u{E01EF}]|[\u{00AD}\u{061C}\u{115F}\u{1160}\u{3164}\u{FFA0}\u{180E}\u{200B}-\u{200F}\u{202A}-\u{202E}\u{2060}-\u{2064}\u{2066}-\u{206F}\u{FEFF}\u{FFF9}-\u{FFFB}\u{13430}-\u{1343F}\u{1BCA0}-\u{1BCA3}\u{1D173}-\u{1D17A}\u{E0001}\u{E0020}-\u{E007F}]/gu;

/**
 * The key of a name, by "When two names are the same" in section 4b of `docs/plans/blueprint/steps/step-1.md`.
 *
 * Decided: the page has the rule of the door too, because it offers the people with a typed name before anybody asks the
 * door. The price is that the rule stands twice, so both tests have the same names.
 */
export function nameKey(name: string): string {
    return name
        .replace(UNSEEN, '')
        .normalize('NFC')
        .replace(/[\s\u0085]+/g, ' ')
        .trim()
        .replace(/[\u2018-\u201B\u2032]/g, "'")
        .replace(/[\u201C-\u201E\u2033]/g, '"')
        .replace(/[\u2010-\u2015\u2212]/g, '-')
        .toLowerCase();
}
