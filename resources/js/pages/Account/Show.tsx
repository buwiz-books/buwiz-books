import type { ReactNode } from 'react';
import { usePage } from '@inertiajs/react';
import { AddToHomeScreen } from '@/components/AddToHomeScreen';
import { LanguageButtons } from '@/components/LanguageButtons';
import type { KnockOffer } from '@/components/evening/KnockChoice';
import { MyPhones, type MyPhone } from '@/components/MyPhones';
import { useIsTouch } from '@/hooks/useBreakpoint';
import { SimpleLayout } from '@/layouts/SimpleLayout';
import { useTexts } from '@/lib/texts';
import type { SharedProps } from '@/types/books';

export default function Show({ phones, knock }: { phones: MyPhone[]; knock: KnockOffer | null }) {
    const { user } = usePage<SharedProps>().props.auth;
    const { t, locale } = useTexts();
    const isPhone = useIsTouch();

    return (
        <SimpleLayout title={t('My account')}>
            <Section id="name" title={t('Name')}>
                <p className="text-lg font-semibold wrap-anywhere">{user?.name}</p>
                <p className="text-sm text-slate-600 wrap-anywhere dark:text-slate-400">{user?.email}</p>
            </Section>
            <Section id="language" title={t('Language')}>
                <LanguageButtons picked={locale} />
            </Section>
            {(knock || phones.length > 0) && (
                <Section id="phones" title={t('My phones')}>
                    <MyPhones phones={phones} offer={knock} />
                </Section>
            )}
            {isPhone && (
                <Section id="phone" title={t('This phone')}>
                    <AddToHomeScreen />
                </Section>
            )}
        </SimpleLayout>
    );
}

function Section({ id, title, children }: { id: string; title: string; children: ReactNode }) {
    return (
        <section
            id={id}
            aria-labelledby={`${id}-title`}
            className="scroll-mt-20 rounded-2xl border border-slate-200 bg-white p-5 dark:border-slate-800 dark:bg-slate-900"
        >
            <h2 id={`${id}-title`} className="mb-3 text-sm font-semibold text-slate-600 dark:text-slate-400">
                {title}
            </h2>
            {children}
        </section>
    );
}
