import { usePage } from '@inertiajs/react';
import { todayInTimezone } from '@/components/transactions/helpers';
import type { SharedProps } from '@/types/books';

export interface BusinessCalendar {
    /** Today in the time zone of the business. */
    today: string;
    /** The month in which the business year starts, 1 to 12. */
    startMonth: number;
}

export function useBusinessCalendar(): BusinessCalendar {
    const { workspace } = usePage<SharedProps>().props;
    return { today: todayInTimezone(workspace?.timezone), startMonth: workspace?.fiscal_year_start_month ?? 1 };
}
