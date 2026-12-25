import {
    clampVoiceRate,
    DEFAULT_VOICE_PREFERENCES,
    listAvailableVoices,
    listen,
    speakFirstLine,
    speechSupport,
    startConversation,
    stopAllSpeech,
    VOICE_RATES,
    voiceStatus,
    type VoicePreferences,
} from './speech';
import { useEffect, useRef, useState } from 'react';
import { AudioLines, Mic, Square, Volume2, X } from 'lucide-react';

export async function prepareImage(file: File): Promise<string> {
    if (!['image/png', 'image/jpeg'].includes(file.type) || file.size > 12_000_000) {
        throw new Error('Choose a PNG or JPEG up to 12 MB.');
    }
    const image = await createImageBitmap(file);
    try {
        const scale = Math.min(1, 1600 / Math.max(image.width, image.height));
        const canvas = document.createElement('canvas');
        canvas.width = Math.max(1, Math.round(image.width * scale));
        canvas.height = Math.max(1, Math.round(image.height * scale));
        const ctx = canvas.getContext('2d');
        if (!ctx) throw new Error('Image preview unavailable.');
        ctx.fillStyle = 'white';
        ctx.fillRect(0, 0, canvas.width, canvas.height);
        ctx.drawImage(image, 0, 0, canvas.width, canvas.height);
        return canvas.toDataURL('image/jpeg', 0.85);
    } finally {
        image.close();
    }
}

/** One at a time: a decoded photo takes far more memory than its file. */
export async function prepareImages(files: File[], prepare = prepareImage): Promise<string[]> {
    const images: string[] = [];
    for (const file of files) images.push(await prepare(file));
    return images;
}

function useAvailableVoices(): SpeechSynthesisVoice[] {
    const [voices, setVoices] = useState<SpeechSynthesisVoice[]>(() => listAvailableVoices());
    useEffect(() => {
        if (typeof window === 'undefined' || !window.speechSynthesis) return;
        const sync = () => setVoices(listAvailableVoices(window.speechSynthesis));
        sync();
        window.speechSynthesis.addEventListener?.('voiceschanged', sync);
        return () => {
            window.speechSynthesis.removeEventListener?.('voiceschanged', sync);
        };
    }, []);
    return voices;
}

export function Voice({
    live,
    voicePrefs = DEFAULT_VOICE_PREFERENCES,
    onVoicePrefsChange,
    accept,
    autoSend,
    close,
}: {
    live: boolean;
    voicePrefs?: VoicePreferences;
    onVoicePrefsChange?: (next: VoicePreferences) => void;
    accept: (text: string) => void;
    /** Sends the words, or returns why they were not sent. */
    autoSend?: (text: string) => string;
    close: () => void;
}) {
    const active = useRef<{ stop(): void; abort?: () => void } | null>(null);
    const [listening, setListening] = useState(false);
    const [words, setWords] = useState('');
    const [error, setError] = useState('');
    const [attempt, setAttempt] = useState(0);
    const [autoSendEnabled, setAutoSendEnabled] = useState(false);
    const [sentNotice, setSentNotice] = useState('');
    const voices = useAvailableVoices();
    const support = speechSupport();
    const Speech = support.Speech;

    const autoSendRef = useRef(autoSend);
    autoSendRef.current = autoSend;

    useEffect(() => {
        if (!Speech || document.hidden) return;
        setListening(true);
        setWords('');
        setError('');
        setSentNotice('');

        const session =
            live && autoSendEnabled && autoSendRef.current
                ? startConversation(Speech, {
                      pauseMs: 1600,
                      onTranscript: (text) => {
                          setSentNotice('');
                          setWords(text);
                      },
                      onSend: (text) => {
                          const problem = autoSendRef.current?.(text);
                          setSentNotice(problem || 'Sent to Books resolver.');
                          if (!problem) setWords('');
                          return !problem;
                      },
                      onEnd: (problem) => {
                          setError(problem);
                          setListening(false);
                      },
                  })
                : listen(Speech, live, setWords, (problem) => {
                      setError(problem);
                      setListening(false);
                  });

        active.current = session;
        function pause() {
            if (!document.hidden) return;
            stopAllSpeech();
            if ('abort' in session && typeof session.abort === 'function') session.abort();
            else session.stop();
            setListening(false);
        }
        document.addEventListener('visibilitychange', pause);
        return () => {
            document.removeEventListener('visibilitychange', pause);
            if ('abort' in session && typeof session.abort === 'function') session.abort();
            else session.stop();
            active.current = null;
        };
    }, [Speech, live, autoSendEnabled, attempt]);

    function handleStopAll() {
        stopAllSpeech();
        active.current?.stop();
        setListening(false);
    }

    return (
        <div className="space-y-2.5 p-2.5" data-testid="assistant-voice-panel">
            <div className="flex items-center gap-2 font-semibold">
                {live ? <AudioLines size={16} /> : <Mic size={16} />}
                <span>{live ? 'Live voice · conversation mode' : 'Dictate a message'}</span>
                <button
                    type="button"
                    className="ml-auto"
                    aria-label="End voice"
                    onClick={() => {
                        handleStopAll();
                        close();
                    }}
                >
                    <X size={16} />
                </button>
            </div>

            <p role="status" className="text-xs text-slate-700 dark:text-slate-200">
                {!support.supported
                    ? support.fallbackMessage
                    : voiceStatus({ error, notice: sentNotice, listening, autoSend: live && autoSendEnabled })}
            </p>

            {words && (
                <p className="max-h-28 overflow-y-auto rounded-lg border border-slate-200/80 bg-slate-50 px-2.5 py-1.5 text-xs dark:border-slate-700/70 dark:bg-slate-900/60">
                    {words}
                </p>
            )}

            {live && (
                <label className="flex items-center gap-2 text-xs text-slate-700 dark:text-slate-200">
                    <input
                        type="checkbox"
                        checked={autoSendEnabled}
                        onChange={(e) => {
                            stopAllSpeech();
                            setAutoSendEnabled(e.target.checked);
                        }}
                        data-testid="voice-conversation-autosend"
                    />
                    Auto-send after pause (runs Books token resolve)
                </label>
            )}

            {onVoicePrefsChange && (
                <div
                    className="grid grid-cols-1 gap-2 rounded-lg border border-slate-200/80 bg-slate-50/80 p-2 text-xs sm:grid-cols-2 dark:border-slate-700/70 dark:bg-slate-900/50"
                    data-testid="voice-preferences-bar"
                >
                    <label className="flex items-center gap-2 sm:col-span-2">
                        <input
                            type="checkbox"
                            checked={voicePrefs.autoReadAloud}
                            onChange={(e) => {
                                if (!e.target.checked) stopAllSpeech();
                                onVoicePrefsChange({ ...voicePrefs, autoReadAloud: e.target.checked });
                            }}
                            data-testid="voice-auto-read-aloud"
                        />
                        Auto read-aloud (first line only)
                    </label>
                    <label className="flex min-w-0 flex-col gap-1">
                        <span className="text-[11px] text-slate-500 dark:text-slate-400">Voice</span>
                        <select
                            aria-label="Voice"
                            data-testid="voice-picker"
                            value={voicePrefs.voiceURI}
                            onChange={(e) => onVoicePrefsChange({ ...voicePrefs, voiceURI: e.target.value })}
                            className="min-w-0 rounded-md border border-slate-300 bg-white px-2 py-1 text-xs dark:border-slate-700 dark:bg-slate-900"
                        >
                            <option value="">Default local voice</option>
                            {voices.map((v) => (
                                <option key={v.voiceURI} value={v.voiceURI}>
                                    {v.name} ({v.lang})
                                </option>
                            ))}
                        </select>
                    </label>
                    <label className="flex min-w-0 flex-col gap-1">
                        <span className="text-[11px] text-slate-500 dark:text-slate-400">Rate</span>
                        <select
                            aria-label="Speech rate"
                            data-testid="voice-rate-picker"
                            value={String(clampVoiceRate(voicePrefs.rate))}
                            onChange={(e) =>
                                onVoicePrefsChange({
                                    ...voicePrefs,
                                    rate: clampVoiceRate(Number(e.target.value)),
                                })
                            }
                            className="min-w-0 rounded-md border border-slate-300 bg-white px-2 py-1 text-xs dark:border-slate-700 dark:bg-slate-900"
                        >
                            {VOICE_RATES.map((rate) => (
                                <option key={rate} value={String(rate)}>
                                    {rate}×
                                </option>
                            ))}
                        </select>
                    </label>
                </div>
            )}

            <p className="text-xs text-[var(--muted)]">
                Your browser may send audio to its speech service.{' '}
                {live && autoSendEnabled
                    ? 'Press Stop at any time.'
                    : 'Review the text before sending, or press Stop at any time.'}
            </p>

            {support.supported && (
                <div className="flex flex-wrap gap-x-4 *:min-h-10">
                    <button
                        type="button"
                        data-testid="voice-stop-or-retry"
                        className="flex items-center gap-2 font-semibold text-violet-600 dark:text-violet-300"
                        onClick={() => (listening ? handleStopAll() : setAttempt(attempt + 1))}
                    >
                        {listening && <Square size={12} fill="currentColor" />}
                        {listening ? 'Stop' : words ? 'Start over' : 'Retry microphone'}
                    </button>
                    {words && !listening && (
                        <button type="button" className="font-semibold" onClick={() => accept(words)}>
                            Use transcript
                        </button>
                    )}
                </div>
            )}
        </div>
    );
}

export function ReadAloud({
    text,
    voicePrefs = DEFAULT_VOICE_PREFERENCES,
}: {
    text: string;
    voicePrefs?: VoicePreferences;
}) {
    const [playing, setPlaying] = useState(false);
    const [error, setError] = useState(false);
    const handle = useRef<{ stop(): void } | null>(null);
    useEffect(
        () => () => {
            handle.current?.stop();
            handle.current = null;
        },
        [],
    );
    function toggle() {
        if (playing) {
            handle.current?.stop();
            handle.current = null;
            setPlaying(false);
            return;
        }
        setError(false);
        handle.current = speakFirstLine(text, voicePrefs, {
            onStart: () => setPlaying(true),
            onEnd: () => {
                handle.current = null;
                setPlaying(false);
            },
            onError: () => {
                handle.current = null;
                setPlaying(false);
                setError(true);
            },
        });
    }
    return (
        <button type="button" onClick={toggle} className="ba-read inline-flex items-center gap-1">
            <Volume2 size={14} />
            {error ? 'Local voice unavailable' : playing ? 'Stop reading' : 'Read aloud'}
        </button>
    );
}
