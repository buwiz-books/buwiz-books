export type SmartUploadErrorKind = 'not-statement' | 'pdf-runtime' | 'picture' | 'server' | 'generic';

const PICTURE_REFUSALS = [
    'the picture has too many pixels',
    'picture preparation is busy',
    "the file isn't a readable png or jpeg image",
    "couldn't prepare the statement image",
];

export function classifyProbeError(status: number, message: string): SmartUploadErrorKind | null {
    if (status >= 500) return 'server';
    if (status !== 422) return null;
    const lower = message.toLowerCase();
    if (lower.includes('does not appear to be a bank statement')) return 'not-statement';
    if (lower.startsWith('pdf runtime unavailable:') || lower.startsWith('pdf runtime unsupported:')) {
        return 'pdf-runtime';
    }
    if (PICTURE_REFUSALS.some((text) => lower.startsWith(text))) return 'picture';
    return 'generic';
}

export function uploadErrorTitle(kind: SmartUploadErrorKind): string {
    switch (kind) {
        case 'not-statement':
            return "This doesn't look like a bank statement";
        case 'pdf-runtime':
            return 'PDF extraction is unavailable right now';
        case 'picture':
            return "This picture couldn't be read";
        case 'server':
            return "This file couldn't be read right now";
        case 'generic':
            return "This file couldn't be processed";
    }
}

export function offersManualEntry(kind: SmartUploadErrorKind | null): boolean {
    return kind === 'pdf-runtime' || kind === 'picture' || kind === 'server';
}
