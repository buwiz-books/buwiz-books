import { useEffect, useRef, useState } from 'react';
import { Mic, Square } from 'lucide-react';
import { QUIET_BUTTON } from '@/components/act/QuestionCard';
import { listen, speechSupport } from '@/components/assistant/speech';
import { useTexts } from '@/lib/texts';

/** An app on the Home Screen of an iPhone. Only Safari has this mark, and speech does not work there. */
const isHomeScreenOfIphone = () =>
    typeof navigator !== 'undefined' && (navigator as Navigator & { standalone?: boolean }).standalone === true;

/**
 * Writes what a person says into the box.
 *
 * Decided: it never sends, also not after a silence, because the person reads the words first. The price is one press
 * more than in the chat.
 */
export function Microphone({
    text,
    longest,
    isBusy,
    onText,
}: {
    text: string;
    /** The most letters that the box takes. */
    longest: number;
    isBusy: boolean;
    onText: (text: string) => void;
}) {
    const { t, said, locale } = useTexts();
    const [isListening, setIsListening] = useState(false);
    const [problem, setProblem] = useState('');
    const session = useRef<ReturnType<typeof listen> | null>(null);
    useEffect(() => () => session.current?.abort(), []);
    /** What stands in the box by this microphone. */
    const written = useRef('');
    // What comes after the press, or after the person types, would take the place of their words.
    useEffect(() => {
        if (!session.current || (!isBusy && text === written.current)) return;
        session.current.abort();
        session.current = null;
        setIsListening(false);
    }, [isBusy, text]);

    if (isHomeScreenOfIphone()) {
        return <p className="text-base">{t('Tap the microphone on your keyboard, or type.')}</p>;
    }
    const { Speech } = speechSupport();
    if (!Speech) return null;
    const start = () => {
        const before = text.trim();
        setProblem('');
        setIsListening(true);
        written.current = text;
        session.current = listen(
            Speech,
            false,
            (words) => {
                written.current = [before, words].filter(Boolean).join(' ').slice(0, longest);
                onText(written.current);
            },
            (error) => {
                session.current = null;
                setIsListening(false);
                setProblem(error);
            },
            locale === 'fil' ? 'fil-PH' : 'en-PH',
        );
    };
    return (
        <div className="space-y-2">
            <button
                type="button"
                aria-disabled={isBusy}
                onClick={() => {
                    if (isBusy) return;
                    if (isListening) session.current?.stop();
                    else start();
                }}
                className={`${QUIET_BUTTON} gap-2`}
            >
                {isListening ? <Square aria-hidden className="size-5" /> : <Mic aria-hidden className="size-5" />}
                {isListening ? t('Stop') : t('Speak')}
            </button>
            <p role="status" className="text-base">
                {isListening ? t('Listening…') : problem && said(problem)}
            </p>
        </div>
    );
}
