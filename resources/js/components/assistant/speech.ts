export interface Recognition {
    continuous: boolean;
    interimResults: boolean;
    onresult: (event: { results: ArrayLike<{ 0: { transcript: string } }> }) => void;
    onerror: (event: { error: string }) => void;
    onend: () => void;
    start(): void;
    stop(): void;
    abort(): void;
}

const problems: Record<string, string> = {
    'not-allowed': 'Microphone blocked. Allow microphone access in site settings and retry.',
    'service-not-allowed': 'Speech recognition is blocked. Check browser privacy settings.',
    'audio-capture': 'No microphone available. Connect one or close other recording apps.',
    network: 'Speech service unreachable. Check your connection and retry.',
    'no-speech': 'No speech detected. Move closer to your microphone and retry.',
    'language-not-supported': 'Speech recognition does not support your browser language.',
    aborted: 'Recording interrupted. Retry when ready.',
};

export function listen(
    Speech: new () => Recognition,
    live: boolean,
    transcript: (text: string) => void,
    end: (error: string) => void,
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
