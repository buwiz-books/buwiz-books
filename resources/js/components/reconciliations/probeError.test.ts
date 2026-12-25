import { expect, it } from 'vitest';
import { classifyProbeError, offersManualEntry } from './probeError';

it('offers manual entry when the server could not read the file', () => {
    const offers = (status: number, message = '') => offersManualEntry(classifyProbeError(status, message));
    expect(offers(503, 'Service Unavailable')).toBe(true);
    expect(offers(500)).toBe(true);
    expect(offers(422, 'PDF runtime unavailable: pdftotext')).toBe(true);
    expect(offers(422, 'The file does not appear to be a bank statement')).toBe(false);
    expect(offers(413)).toBe(false);
});

it('offers manual entry when a picture could not be prepared for reading', () => {
    for (const message of [
        'The picture has too many pixels to read; upload a smaller one',
        'Picture preparation is busy; retry the upload in a few seconds',
        "The file isn't a readable PNG or JPEG image",
        "Couldn't prepare the statement image",
    ]) {
        expect(offersManualEntry(classifyProbeError(422, message)), message).toBe(true);
    }
    expect(offersManualEntry(classifyProbeError(422, 'Statement files must be 25 MB or smaller'))).toBe(false);
});
