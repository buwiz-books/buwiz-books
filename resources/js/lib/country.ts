import type { ComboboxOption } from '@/components/ui/combobox-shared';

export function isPhilippineWorkspace(workspace: { country_code: string | null } | null | undefined): boolean {
    return workspace?.country_code === 'PH';
}

const regionNames = new Intl.DisplayNames(['en'], { type: 'region' });

export function countryOptions(codes: string[]): ComboboxOption[] {
    return codes
        .map((code) => ({ value: code, label: regionNames.of(code) ?? code, sublabel: code }))
        .sort((a, b) => a.label.localeCompare(b.label, 'en'));
}

const START_VALUES: Record<string, { currency: string; timezone: string }> = {
    PH: { currency: 'PHP', timezone: 'Asia/Manila' },
    US: { currency: 'USD', timezone: 'America/New_York' },
    CA: { currency: 'CAD', timezone: 'America/New_York' },
    GB: { currency: 'GBP', timezone: 'Europe/London' },
    IE: { currency: 'EUR', timezone: 'Europe/London' },
    DE: { currency: 'EUR', timezone: 'Europe/Berlin' },
    FR: { currency: 'EUR', timezone: 'Europe/Berlin' },
    ES: { currency: 'EUR', timezone: 'Europe/Berlin' },
    IT: { currency: 'EUR', timezone: 'Europe/Berlin' },
    NL: { currency: 'EUR', timezone: 'Europe/Berlin' },
    SG: { currency: 'SGD', timezone: 'Asia/Singapore' },
    MY: { currency: 'MYR', timezone: 'Asia/Singapore' },
    HK: { currency: 'HKD', timezone: 'Asia/Hong_Kong' },
    JP: { currency: 'JPY', timezone: 'Asia/Tokyo' },
    AU: { currency: 'AUD', timezone: 'Australia/Sydney' },
};

/** The currency and timezone the create form fills in. Another country starts with no currency, so nobody keeps PHP by mistake. */
export function startValuesForCountry(code: string): { currency: string; timezone: string } {
    return START_VALUES[code] ?? { currency: '', timezone: 'UTC' };
}
