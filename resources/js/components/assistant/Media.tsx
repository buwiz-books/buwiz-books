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

interface Recognition {
    continuous: boolean;
    interimResults: boolean;
    onresult: (event: { results: ArrayLike<{ 0: { transcript: string } }> }) => void;
    onerror: () => void;
    onend: () => void;
    start(): void;
    stop(): void;
    abort(): void;
}

export function Voice({ live, accept, close }: { live: boolean; accept: (text: string) => void; close: () => void }) {
    const engine = window as Window & {
        SpeechRecognition?: new () => Recognition;
        webkitSpeechRecognition?: new () => Recognition;
    };
    const Speech = engine.SpeechRecognition ?? engine.webkitSpeechRecognition;
    const active = useRef<Recognition | null>(null);
    const [listening, setListening] = useState(false);
    const [words, setWords] = useState('');
    const [error, setError] = useState('');
    useEffect(() => {
        const stop = () => {
            const mic = active.current;
            active.current = null;
            mic?.abort();
            setListening(false);
        };
        document.addEventListener('visibilitychange', stop);
        return () => {
            document.removeEventListener('visibilitychange', stop);
            stop();
        };
    }, []);

    function start() {
        if (!Speech) return;
        const mic = new Speech();
        active.current = mic;
        mic.continuous = live;
        mic.interimResults = true;
        mic.onresult = (event) => {
            if (active.current === mic) setWords(Array.from(event.results, (row) => row[0].transcript).join(' '));
        };
        mic.onend = () => {
            if (active.current !== mic) return;
            active.current = null;
            setListening(false);
        };
        mic.onerror = () => {
            if (active.current === mic) setError('Voice unavailable. Check your microphone and browser permissions.');
            mic.onend();
        };
        setListening(true);
        setError('');
        setWords('');
        try {
            mic.start();
        } catch {
            mic.onerror();
        }
    }

    return (
        <div className="space-y-2 p-2">
            <div className="flex items-center gap-2 font-semibold">
                {live ? <AudioLines size={16} /> : <Mic size={16} />}
                {live ? 'Live voice · continuous transcription' : 'Dictate a message'}
                <button className="ml-auto" aria-label="End voice" onClick={close}>
                    <X size={16} />
                </button>
            </div>
            <p>
                {!Speech
                    ? 'Speech recognition is not supported in this browser.'
                    : error ||
                      words ||
                      (listening
                          ? 'Listening…'
                          : 'Your browser may send audio to its speech service. Review the text before sending to Books.')}
            </p>
            {Speech && (
                <div className="flex gap-3">
                    <button
                        className="flex items-center gap-2 font-semibold text-violet-600 dark:text-violet-300"
                        onClick={() => (listening ? active.current?.stop() : start())}
                    >
                        {listening && <Square size={12} fill="currentColor" />}
                        {listening ? 'Stop listening' : words ? 'Start over' : 'Start microphone'}
                    </button>
                    {words && !listening && (
                        <button className="font-semibold" onClick={() => accept(words)}>
                            Use transcript
                        </button>
                    )}
                </div>
            )}
        </div>
    );
}

export function ReadAloud({ text }: { text: string }) {
    const [playing, setPlaying] = useState(false);
    const [error, setError] = useState(false);
    const current = useRef<SpeechSynthesisUtterance | null>(null);
    useEffect(
        () => () => {
            if (current.current) window.speechSynthesis.cancel();
        },
        [],
    );
    function toggle() {
        const speaker = window.speechSynthesis;
        const voice = speaker?.getVoices().find((v) => v.localService && v.lang.startsWith('en'));
        if (!voice) return setError(true);
        speaker.cancel();
        if (playing) return setPlaying(false);
        const utterance = new SpeechSynthesisUtterance(text);
        utterance.voice = voice;
        current.current = utterance;
        utterance.onend = utterance.onerror = () => {
            if (current.current === utterance) {
                current.current = null;
                setPlaying(false);
            }
        };
        setPlaying(true);
        setError(false);
        speaker.speak(utterance);
    }
    return (
        <button onClick={toggle} className="inline-flex items-center gap-1">
            <Volume2 size={14} />
            {error ? 'Local voice unavailable' : playing ? 'Stop reading' : 'Read aloud'}
        </button>
    );
}
