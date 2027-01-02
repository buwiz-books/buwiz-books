import { afterEach, describe, expect, it, vi } from 'vitest';
import {
    clampVoiceRate,
    firstSpokenLine,
    listAvailableVoices,
    listen,
    speakFirstLine,
    speechSupport,
    startConversation,
    stopAllSpeech,
    voiceStatus,
    type Recognition,
} from './speech';

function createMockSpeechClass() {
    const sessions: Recognition[] = [];
    class Speech implements Recognition {
        continuous = false;
        interimResults = false;
        onerror!: Recognition['onerror'];
        onresult!: Recognition['onresult'];
        onend!: Recognition['onend'];
        start() {
            sessions.push(this);
        }
        stop() {
            this.onend();
        }
        abort() {
            this.onend();
        }
    }
    return { Speech, sessions };
}

function voice(live = true) {
    vi.useFakeTimers();
    const { Speech, sessions } = createMockSpeechClass();
    const text = vi.fn(),
        end = vi.fn();
    const controls = listen(Speech, live, text, end);
    return { sessions, text, end, controls };
}

afterEach(() => vi.useRealTimers());

describe('Microphone ownership', () => {
    it('starts immediately and only restarts live sessions after silence', () => {
        const { sessions, text, controls } = voice();
        expect(sessions).toHaveLength(1);
        sessions[0].onresult({ results: [[{ transcript: 'one' }]] });
        sessions[0].onerror({ error: 'no-speech' });
        sessions[0].onend();
        vi.advanceTimersByTime(500);
        sessions[1].onresult({ results: [[{ transcript: 'two' }]] });
        expect(text).toHaveBeenLastCalledWith('one two');
        controls.stop();
        vi.runAllTimers();
        expect(sessions).toHaveLength(2);
    });
    it('cancels pending restarts and ignores stale callbacks', () => {
        const { sessions, controls, text } = voice();
        sessions[0].onend();
        controls.abort();
        vi.runAllTimers();
        sessions[0].onresult({ results: [[{ transcript: 'late' }]] });
        expect(text).not.toHaveBeenCalled();
        expect(sessions).toHaveLength(1);
    });
    it('does not retry a denied microphone or completed dictation', () => {
        const { sessions, end } = voice();
        sessions[0].onerror({ error: 'not-allowed' });
        sessions[0].onend();
        expect(end).toHaveBeenCalledWith(expect.stringContaining('site settings'));
        const once = voice(false);
        once.sessions[0].onend();
        vi.runAllTimers();
        expect(sessions).toHaveLength(1);
        expect(once.sessions).toHaveLength(1);
    });
});

it('listens in the language that it is given, and else in the one of the browser', () => {
    const { Speech, sessions } = createMockSpeechClass();
    for (const language of ['fil-PH', 'en-PH', undefined] as const) listen(Speech, false, vi.fn(), vi.fn(), language);
    startConversation(Speech, { onTranscript: vi.fn(), onSend: vi.fn(), onEnd: vi.fn() });
    expect(sessions.map(({ lang }) => lang)).toEqual(['fil-PH', 'en-PH', undefined, undefined]);
});

describe('F12.1 speech support fallback', () => {
    it('reports HTTPS requirement when insecure and browser fallback when unsupported', () => {
        const insecure = speechSupport({ isSecureContext: false } as unknown as Window);
        expect(insecure.supported).toBe(false);
        expect(insecure.fallbackMessage).toContain('HTTPS');

        const unsupported = speechSupport({ isSecureContext: true } as unknown as Window);
        expect(unsupported.supported).toBe(false);
        expect(unsupported.fallbackMessage).toContain('Chrome');

        const { Speech } = createMockSpeechClass();
        const webkit = speechSupport({
            isSecureContext: true,
            webkitSpeechRecognition: Speech,
        } as unknown as Window & { webkitSpeechRecognition: typeof Speech });
        expect(webkit.supported).toBe(true);
        expect(webkit.Speech).toBe(Speech);
    });
});

describe('F12.2 conversation mode (auto-send, barge-in, stop always wins)', () => {
    it('auto-sends spoken transcript after pause and cancels active TTS on barge-in', () => {
        vi.useFakeTimers();
        const { Speech, sessions } = createMockSpeechClass();
        const cancel = vi.fn();
        const speaker = { cancel } as unknown as SpeechSynthesis;
        const onTranscript = vi.fn();
        const onSend = vi.fn();
        const onEnd = vi.fn();

        startConversation(Speech, {
            pauseMs: 1200,
            speaker,
            onTranscript,
            onSend,
            onEnd,
        });

        sessions[0].onresult({ results: [[{ transcript: 'Show Cash in Bank for December' }]] });
        expect(cancel).toHaveBeenCalledTimes(1);
        expect(onTranscript).toHaveBeenCalledWith('Show Cash in Bank for December');
        expect(onSend).not.toHaveBeenCalled();

        vi.advanceTimersByTime(1200);
        expect(onSend).toHaveBeenCalledTimes(1);
        expect(onSend).toHaveBeenCalledWith('Show Cash in Bank for December');
    });

    it('says whether the microphone is open, also right after a question was sent', () => {
        const listening = { error: '', notice: '', listening: true, autoSend: true };
        expect(voiceStatus(listening)).toContain('pauses auto-send');
        expect(voiceStatus({ ...listening, autoSend: false })).toBe('Listening…');
        expect(voiceStatus({ ...listening, notice: 'Sent to Books resolver.' })).toBe(
            'Sent to Books resolver. Listening…',
        );
        const stopped = { ...listening, listening: false };
        expect(voiceStatus({ ...stopped, notice: 'Sent to Books resolver.' })).toBe('Microphone off');
        expect(voiceStatus({ ...stopped, error: 'Microphone blocked.' })).toBe('Microphone blocked.');
    });

    it('enforces Stop always wins during pause countdown and ignores late speech', () => {
        vi.useFakeTimers();
        const { Speech, sessions } = createMockSpeechClass();
        const cancel = vi.fn();
        const speaker = { cancel } as unknown as SpeechSynthesis;
        const onSend = vi.fn();
        const onEnd = vi.fn();

        const conv = startConversation(Speech, {
            pauseMs: 1200,
            speaker,
            onTranscript: vi.fn(),
            onSend,
            onEnd,
        });

        sessions[0].onresult({ results: [[{ transcript: 'Account activity' }]] });
        vi.advanceTimersByTime(600);
        conv.stop();
        vi.advanceTimersByTime(2000);
        sessions[0].onresult({ results: [[{ transcript: 'Late trailing words' }]] });

        expect(onSend).not.toHaveBeenCalled();
        expect(cancel).toHaveBeenCalled();
        expect(onEnd).toHaveBeenCalledWith('');
    });
});

describe('F12.3 first-line read-aloud and voice/rate preferences', () => {
    it('extracts only the first non-empty spoken line and strips Markdown', () => {
        const reply = [
            '',
            '---',
            '## **Cash in Bank** moved `₱106,550` in [December 2026](/w/manila-trading/ledger).',
            'Second line with table details that should never be spoken.',
            '| Account | Amount |',
        ].join('\n');
        expect(firstSpokenLine(reply)).toBe('Cash in Bank moved ₱106,550 in December 2026.');
    });

    it('speaks only the first line with chosen voice and clamped rate, and Stop cancels cleanly', () => {
        const spoken: Array<{ text: string; rate: number; voice?: SpeechSynthesisVoice | null }> = [];
        const cancel = vi.fn();
        const localVoice = {
            voiceURI: 'voice-en-local',
            name: 'Local EN',
            lang: 'en-US',
            localService: true,
        } as SpeechSynthesisVoice;
        const altVoice = {
            voiceURI: 'voice-en-alt',
            name: 'Alt EN',
            lang: 'en-GB',
            localService: true,
        } as SpeechSynthesisVoice;
        const speaker = {
            getVoices: () => [localVoice, altVoice],
            cancel,
            speak(u: SpeechSynthesisUtterance) {
                spoken.push({ text: u.text, rate: u.rate, voice: u.voice });
            },
        } as unknown as SpeechSynthesis;

        class FakeUtterance {
            text: string;
            voice: SpeechSynthesisVoice | null = null;
            rate = 1;
            onend: (() => void) | null = null;
            onerror: (() => void) | null = null;
            constructor(text: string) {
                this.text = text;
            }
        }

        const onStart = vi.fn();
        const onEnd = vi.fn();
        const handle = speakFirstLine(
            'First line answer.\nSecond line details.',
            { voiceURI: 'voice-en-alt', rate: 2.5 },
            {
                speaker,
                Utterance: FakeUtterance as unknown as new (text: string) => SpeechSynthesisUtterance,
                onStart,
                onEnd,
            },
        );

        expect(onStart).toHaveBeenCalledTimes(1);
        expect(spoken).toHaveLength(1);
        expect(spoken[0].text).toBe('First line answer.');
        expect(spoken[0].rate).toBe(1.5);
        expect(spoken[0].voice?.voiceURI).toBe('voice-en-alt');
        expect(clampVoiceRate(0.2)).toBe(0.75);

        handle.stop();
        stopAllSpeech(speaker);
        expect(cancel).toHaveBeenCalled();
    });

    it('ends the reading that another one replaces, and stops only its own', () => {
        const cancel = vi.fn();
        const speaker = {
            getVoices: () => [{ voiceURI: 'local', lang: 'en-US', localService: true }],
            cancel,
            speak: vi.fn(),
        } as unknown as SpeechSynthesis;
        const read = (text: string, onEnd: () => void) =>
            speakFirstLine(
                text,
                { voiceURI: '', rate: 1 },
                {
                    speaker,
                    Utterance: class {} as unknown as new (text: string) => SpeechSynthesisUtterance,
                    onEnd,
                },
            );
        const first = vi.fn(),
            second = vi.fn(),
            third = vi.fn();
        const a = read('Answer A', first);
        const b = read('Answer B', second);
        expect(first).toHaveBeenCalledTimes(1);

        cancel.mockClear();
        a.stop();
        expect(cancel).not.toHaveBeenCalled();
        expect(second).not.toHaveBeenCalled();

        stopAllSpeech(speaker);
        expect(second).toHaveBeenCalledTimes(1);
        cancel.mockClear();
        b.stop();
        expect(cancel).not.toHaveBeenCalled();

        read('Answer C', third).stop();
        stopAllSpeech(speaker);
        expect(third).not.toHaveBeenCalled();
        expect(first).toHaveBeenCalledTimes(1);
        expect(second).toHaveBeenCalledTimes(1);
    });

    it('never falls back to a remote voice when Default local voice is selected', () => {
        const speak = vi.fn();
        const remoteVoice = {
            voiceURI: 'voice-remote-cloud',
            name: 'Cloud EN',
            lang: 'en-US',
            localService: false,
        } as SpeechSynthesisVoice;
        const speaker = {
            getVoices: () => [remoteVoice],
            cancel: vi.fn(),
            speak,
        } as unknown as SpeechSynthesis;
        class FakeUtterance {
            text: string;
            constructor(text: string) {
                this.text = text;
            }
        }
        const onError = vi.fn();
        const handle = speakFirstLine(
            'Confidential workspace total.',
            { voiceURI: '', rate: 1 },
            {
                speaker,
                Utterance: FakeUtterance as unknown as new (text: string) => SpeechSynthesisUtterance,
                onError,
            },
        );
        expect(speak).not.toHaveBeenCalled();
        expect(handle.spoken).toBe('');
        expect(onError).toHaveBeenCalledTimes(1);
    });

    it('offers and uses only voices on this device', () => {
        const voice = (voiceURI: string, lang: string, localService: boolean) =>
            ({ voiceURI, name: voiceURI, lang, localService }) as SpeechSynthesisVoice;
        const online = voice('online', 'en-US', false);
        const spanish = voice('spanish', 'es-ES', true);
        const english = voice('english', 'en-US', true);
        const speak = vi.fn();
        const speakerWith = (voices: SpeechSynthesisVoice[]) =>
            ({ getVoices: () => voices, cancel: vi.fn(), speak }) as unknown as SpeechSynthesis;
        expect(listAvailableVoices(speakerWith([online, spanish, english]))).toEqual([english, spanish]);

        const onError = vi.fn();
        const read = (voices: SpeechSynthesisVoice[]) =>
            speakFirstLine(
                'Cash: PHP 10.00',
                { voiceURI: 'online', rate: 1 },
                {
                    speaker: speakerWith(voices),
                    Utterance: class {} as unknown as new (text: string) => SpeechSynthesisUtterance,
                    onError,
                },
            );
        read([online, english]);
        expect(speak.mock.lastCall?.[0].voice).toBe(english);
        expect(onError).not.toHaveBeenCalled();
        speak.mockClear();
        read([online]);
        expect(speak).not.toHaveBeenCalled();
        expect(onError).toHaveBeenCalledTimes(1);
    });

    it('rearms conversation mode after auto-send so follow-ups and barge-in keep working', () => {
        vi.useFakeTimers();
        try {
            const sessions: Array<{
                onresult: (e: { results: ArrayLike<{ 0: { transcript: string } }> }) => void;
                abort: () => void;
            }> = [];
            class FakeSpeech {
                continuous = false;
                interimResults = false;
                onresult: (e: { results: ArrayLike<{ 0: { transcript: string } }> }) => void = () => {};
                onerror: (e: { error: string }) => void = () => {};
                onend: () => void = () => {};
                start() {
                    sessions.push(this);
                }
                stop() {}
                abort() {}
            }
            const onSend = vi.fn(() => true);
            const conv = startConversation(FakeSpeech, {
                pauseMs: 800,
                speaker: { cancel: vi.fn() } as unknown as SpeechSynthesis,
                onTranscript: vi.fn(),
                onSend,
                onEnd: vi.fn(),
            });

            sessions[0].onresult({ results: [[{ transcript: 'First question' }]] });
            vi.advanceTimersByTime(800);
            expect(onSend).toHaveBeenCalledWith('First question');
            expect(sessions).toHaveLength(2);

            sessions[1].onresult({ results: [[{ transcript: 'Follow-up question' }]] });
            vi.advanceTimersByTime(800);
            expect(onSend).toHaveBeenCalledWith('Follow-up question');

            conv.stop();
        } finally {
            vi.useRealTimers();
        }
    });
});
