export interface Recognition {
    lang?: string;
    continuous: boolean;
    interimResults: boolean;
    onresult: (event: { results: ArrayLike<{ 0: { transcript: string } }> }) => void;
    onerror: (event: { error: string }) => void;
    onend: () => void;
    start(): void;
    stop(): void;
    abort(): void;
}

export interface SpeechSupport {
    supported: boolean;
    Speech?: new () => Recognition;
    secureContext: boolean;
    fallbackMessage: string;
}

export interface VoicePreferences {
    autoReadAloud: boolean;
    voiceURI: string;
    rate: number;
}

export const VOICE_RATES = [0.8, 1, 1.25, 1.5] as const;

export const DEFAULT_VOICE_PREFERENCES: VoicePreferences = {
    autoReadAloud: false,
    voiceURI: '',
    rate: 1,
};

const VOICE_PREFS_STORAGE_KEY = 'books_assistant_voice_prefs_v1';

const problems: Record<string, string> = {
    'not-allowed': 'Microphone blocked. Allow microphone access in site settings and retry.',
    'service-not-allowed': 'Speech recognition is blocked. Check browser privacy settings.',
    'audio-capture': 'No microphone available. Connect one or close other recording apps.',
    network: 'Speech service unreachable. Check your connection and retry.',
    'no-speech': 'No speech detected. Move closer to your microphone and retry.',
    'language-not-supported': 'Speech recognition does not support your browser language.',
    aborted: 'Recording interrupted. Retry when ready.',
};

export function clampVoiceRate(rate: number): number {
    if (!Number.isFinite(rate)) return 1;
    return Math.min(1.5, Math.max(0.75, Math.round(rate * 100) / 100));
}

export function loadVoicePreferences(): VoicePreferences {
    if (typeof window === 'undefined') return { ...DEFAULT_VOICE_PREFERENCES };
    try {
        const raw = window.localStorage.getItem(VOICE_PREFS_STORAGE_KEY);
        if (!raw) return { ...DEFAULT_VOICE_PREFERENCES };
        const parsed = JSON.parse(raw) as Partial<VoicePreferences>;
        return {
            autoReadAloud: Boolean(parsed.autoReadAloud),
            voiceURI: typeof parsed.voiceURI === 'string' ? parsed.voiceURI : '',
            rate: clampVoiceRate(typeof parsed.rate === 'number' ? parsed.rate : 1),
        };
    } catch {
        return { ...DEFAULT_VOICE_PREFERENCES };
    }
}

export function saveVoicePreferences(prefs: VoicePreferences): void {
    if (typeof window === 'undefined') return;
    try {
        window.localStorage.setItem(
            VOICE_PREFS_STORAGE_KEY,
            JSON.stringify({
                autoReadAloud: Boolean(prefs.autoReadAloud),
                voiceURI: prefs.voiceURI,
                rate: clampVoiceRate(prefs.rate),
            }),
        );
    } catch {
        // Ignore storage quota / private-mode failures.
    }
}

export function speechSupport(
    win:
        | (Window & { SpeechRecognition?: new () => Recognition; webkitSpeechRecognition?: new () => Recognition })
        | undefined = typeof window === 'undefined'
        ? undefined
        : (window as Window & {
              SpeechRecognition?: new () => Recognition;
              webkitSpeechRecognition?: new () => Recognition;
          }),
): SpeechSupport {
    if (!win) {
        return {
            supported: false,
            secureContext: false,
            fallbackMessage: 'Speech recognition is unavailable in this environment. Type your message instead.',
        };
    }
    const secureContext = win.isSecureContext !== false;
    const Speech = win.SpeechRecognition ?? win.webkitSpeechRecognition;
    if (!secureContext) {
        return {
            supported: false,
            secureContext: false,
            fallbackMessage:
                'Microphone dictation requires HTTPS (or localhost). Open Books over HTTPS or type your message.',
        };
    }
    if (!Speech) {
        return {
            supported: false,
            secureContext: true,
            fallbackMessage:
                'Speech recognition is unavailable in this browser. Use Chrome on desktop or Android, or Safari on iOS over HTTPS — or type your message.',
        };
    }
    return {
        supported: true,
        Speech,
        secureContext: true,
        fallbackMessage: '',
    };
}

/**
 * Extracts only the first non-empty spoken line of an assistant reply so auto read-aloud
 * and conversation mode never read out multi-line tables or evidence lists ("Reads first line only").
 */
export function firstSpokenLine(text: string): string {
    const lines = text.split(/\r?\n/);
    for (const raw of lines) {
        const trimmed = raw.trim();
        if (!trimmed) continue;
        // Skip pure Markdown table divider or horizontal rule lines.
        if (/^[-|:=\s]+$/.test(trimmed)) continue;
        const cleaned = trimmed
            .replace(/^#{1,6}\s+/, '')
            .replace(/^[-*+]\s+/, '')
            .replace(/^\d+\.\s+/, '')
            .replace(/\[([^\]]+)\]\([^)]+\)/g, '$1')
            .replace(/[`*_~]+/g, '')
            .replace(/\s+/g, ' ')
            .trim();
        if (cleaned) {
            return cleaned.length > 220 ? `${cleaned.slice(0, 217).trimEnd()}…` : cleaned;
        }
    }
    return '';
}

/** Only voices on this device: a reading can hold names and amounts. English voices come first. */
export function listAvailableVoices(
    speaker: SpeechSynthesis | undefined = typeof window === 'undefined' ? undefined : window.speechSynthesis,
): SpeechSynthesisVoice[] {
    if (!speaker || typeof speaker.getVoices !== 'function') return [];
    const voices = speaker.getVoices().filter((v) => v.localService);
    const english = voices.filter((v) => v.lang.toLowerCase().startsWith('en'));
    return [...english, ...voices.filter((v) => !english.includes(v))];
}

let speechGeneration = 0;
let endReading: (() => void) | undefined;

/** Browsers may report a cancelled reading late or not at all, so its owner is told here. */
function supersedeReading() {
    const end = endReading;
    endReading = undefined;
    speechGeneration += 1;
    end?.();
}

export function stopAllSpeech(
    speaker: SpeechSynthesis | undefined = typeof window === 'undefined' ? undefined : window.speechSynthesis,
): void {
    supersedeReading();
    speaker?.cancel();
}

export function speakFirstLine(
    text: string,
    prefs: Pick<VoicePreferences, 'voiceURI' | 'rate'>,
    options?: {
        speaker?: SpeechSynthesis;
        Utterance?: new (text: string) => SpeechSynthesisUtterance;
        onStart?: () => void;
        onEnd?: () => void;
        onError?: () => void;
    },
): { stop(): void; spoken: string } {
    const speaker = options?.speaker ?? (typeof window === 'undefined' ? undefined : window.speechSynthesis);
    const Utterance =
        options?.Utterance ?? (typeof window === 'undefined' ? undefined : window.SpeechSynthesisUtterance);
    const spoken = firstSpokenLine(text);
    if (!speaker || !Utterance || !spoken) {
        options?.onError?.();
        return { stop() {}, spoken: '' };
    }
    const voices = listAvailableVoices(speaker);
    const chosen = (prefs.voiceURI ? voices.find((v) => v.voiceURI === prefs.voiceURI) : undefined) ?? voices[0];
    if (!chosen) {
        options?.onError?.();
        return { stop() {}, spoken: '' };
    }

    supersedeReading();
    const gen = speechGeneration;
    endReading = options?.onEnd;
    speaker.cancel();
    const utterance = new Utterance(spoken);
    utterance.voice = chosen;
    utterance.rate = clampVoiceRate(prefs.rate);
    utterance.onend = () => {
        if (gen !== speechGeneration) return;
        endReading = undefined;
        options?.onEnd?.();
    };
    utterance.onerror = () => {
        if (gen !== speechGeneration) return;
        endReading = undefined;
        options?.onError?.();
    };
    options?.onStart?.();
    speaker.speak(utterance);

    return {
        spoken,
        stop() {
            if (gen !== speechGeneration) return;
            endReading = undefined;
            speechGeneration += 1;
            speaker.cancel();
        },
    };
}

export type SpokenLanguage = 'fil-PH' | 'en-PH';

export function listen(
    Speech: new () => Recognition,
    live: boolean,
    transcript: (text: string) => void,
    end: (error: string) => void,
    /** Without one the browser takes its own. */
    language?: SpokenLanguage,
) {
    let active: Recognition | undefined;
    let restart: ReturnType<typeof setTimeout> | undefined;
    let stopped = false;
    let words = '';
    let emptySessions = 0;

    function finish(error = '') {
        stopped = true;
        active = undefined;
        clearTimeout(restart);
        end(error);
    }
    function begin() {
        const previous = words;
        try {
            const mic = new Speech();
            active = mic;
            if (language) mic.lang = language;
            mic.continuous = live;
            mic.interimResults = true;
            mic.onresult = ({ results }) => {
                if (mic !== active) return;
                words = [previous, ...Array.from(results, (row) => row[0].transcript.trim())].filter(Boolean).join(' ');
                transcript(words);
            };
            mic.onerror = ({ error }) => {
                if (mic !== active || (live && error === 'no-speech')) return;
                finish(problems[error] ?? 'Speech recognition failed. Retry or type your message.');
            };
            mic.onend = () => {
                if (mic !== active) return;
                active = undefined;
                if (stopped || !live) return finish(!stopped && !words ? problems['no-speech'] : '');
                emptySessions = previous === words ? emptySessions + 1 : 0;
                if (emptySessions >= 5) return finish('Live voice paused after repeated silence. Restart when ready.');
                restart = setTimeout(begin, 300 * Math.max(1, emptySessions));
            };
            mic.start();
        } catch (error) {
            finish(
                error instanceof DOMException && error.name === 'NotAllowedError'
                    ? problems['not-allowed']
                    : 'Could not start the microphone. Close other voice sessions and retry.',
            );
        }
    }
    begin();
    return {
        stop() {
            stopped = true;
            if (active) active.stop();
            else finish();
        },
        abort() {
            const mic = active;
            stopped = true;
            active = undefined;
            clearTimeout(restart);
            mic?.abort();
        },
    };
}

export function voiceStatus({
    error,
    notice,
    listening,
    autoSend,
}: {
    error: string;
    notice: string;
    listening: boolean;
    autoSend: boolean;
}): string {
    if (error) return error;
    if (!listening) return 'Microphone off';
    if (notice) return `${notice} Listening…`;
    return autoSend ? 'Listening… pauses auto-send through Books resolver. Stop always wins.' : 'Listening…';
}

export interface ConversationOptions {
    pauseMs?: number;
    speaker?: SpeechSynthesis;
    onTranscript: (text: string) => void;
    onSend: (text: string) => boolean | void;
    onEnd: (error: string) => void;
}

/**
 * Conversation mode loop (F12.2):
 * - Auto-sends after `pauseMs` of silence once non-empty speech arrives (routed through F4/F5 resolve),
 *   then rearms listening so users can barge in on replies or ask follow-up questions.
 * - Barge-in immediately cancels any active TTS when the user speaks.
 * - Stop always wins: calling `stop()` or `bargeIn()` cancels pending auto-send, stops TTS, and aborts mic.
 */
export function startConversation(Speech: new () => Recognition, options: ConversationOptions) {
    const pauseMs = options.pauseMs ?? 1600;
    let stopped = false;
    let latest = '';
    let pauseTimer: ReturnType<typeof setTimeout> | undefined;
    let session: ReturnType<typeof listen> | undefined;
    let turnGeneration = 0;

    function clearPause() {
        if (pauseTimer !== undefined) {
            clearTimeout(pauseTimer);
            pauseTimer = undefined;
        }
    }

    function arm() {
        if (stopped) return;
        const gen = ++turnGeneration;
        latest = '';
        session = listen(
            Speech,
            true,
            (words) => {
                if (stopped || gen !== turnGeneration) return;
                const trimmed = words.trim();
                if (!trimmed) return;
                // Barge-in: speaking immediately stops any ongoing read-aloud.
                stopAllSpeech(options.speaker);
                latest = trimmed;
                options.onTranscript(trimmed);
                clearPause();
                pauseTimer = setTimeout(() => {
                    if (stopped || gen !== turnGeneration || !latest) return;
                    const toSend = latest;
                    latest = '';
                    const current = session;
                    session = undefined;
                    turnGeneration += 1;
                    current?.abort();
                    options.onSend(toSend);
                    if (!stopped) arm();
                }, pauseMs);
            },
            (error) => {
                if (stopped || gen !== turnGeneration) return;
                clearPause();
                options.onEnd(error);
            },
        );
    }

    arm();

    return {
        bargeIn() {
            stopAllSpeech(options.speaker);
            clearPause();
        },
        stop() {
            stopped = true;
            turnGeneration += 1;
            clearPause();
            stopAllSpeech(options.speaker);
            session?.abort();
            session = undefined;
            options.onEnd('');
        },
    };
}
