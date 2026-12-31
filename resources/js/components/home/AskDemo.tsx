import { useEffect, useRef, useState } from 'react';
import type { AskDemo as Player } from './askDemo/player';

const STEPS = [
    { name: 'Ask', caption: 'Ask in your own words. The answer comes from your books.' },
    { name: 'Tidy up', caption: 'It drafts what is missing. Nothing is saved until you approve.' },
];

/** The width at which the demo switches to the phone screens, and the viewport each layout is drawn in. */
const PHONE_BELOW = 560;
const PHONE = { width: 390, height: 700 };
const COMPUTER = { width: 1280, height: 800 };

export function AskDemo({ dark }: { dark: boolean }) {
    const windowRef = useRef<HTMLDivElement>(null);
    const frameRef = useRef<HTMLIFrameElement>(null);
    const player = useRef<Player | null>(null);
    const latest = useRef({ dark, step: 0, onScreen: false });
    const [width, setWidth] = useState(0);
    const [loads, setLoads] = useState(0);
    const [step, setStep] = useState(0);
    const [paused, setPaused] = useState(false);
    const [done, setDone] = useState(false);

    const phone = width > 0 && width < PHONE_BELOW;
    const screen = phone ? PHONE : COMPUTER;
    const scale = width / screen.width;

    useEffect(() => {
        const box = windowRef.current!;
        const resize = new ResizeObserver(([entry]) => {
            if (entry && entry.contentRect.width > 0) setWidth(entry.contentRect.width);
        });
        const visibility = new IntersectionObserver(
            ([entry]) => {
                latest.current.onScreen = entry!.isIntersecting;
                player.current?.setOnScreen(entry!.isIntersecting);
            },
            { threshold: 0.25 },
        );
        resize.observe(box);
        visibility.observe(box);
        return () => {
            resize.disconnect();
            visibility.disconnect();
        };
    }, []);

    const mountPlayer = async () => {
        const { mountAskDemo } = await import('./askDemo/player');
        if (!frameRef.current?.contentDocument) return;
        player.current?.stop();
        const mounted = mountAskDemo(frameRef.current, {
            onStep: (next) => {
                latest.current.step = next;
                setStep(next);
                setDone(false);
            },
            onPaused: setPaused,
            onDone: () => setDone(true),
        });
        mounted.setDark(latest.current.dark);
        mounted.setOnScreen(latest.current.onScreen);
        player.current = mounted;
        setLoads((count) => count + 1);
    };

    useEffect(() => () => player.current?.stop(), []);

    useEffect(() => {
        latest.current.dark = dark;
        player.current?.setDark(dark);
    }, [dark]);

    // The phone and computer screens differ, so the step starts again when the layout changes.
    useEffect(() => {
        if (loads > 0) player.current?.start(latest.current.step);
    }, [loads, phone]);

    const playPause = () => {
        if (done) player.current?.start(0);
        else player.current?.setPaused(!paused);
    };

    return (
        <div className="ask-demo">
            <div className="ask-demo-steps" role="group" aria-label="Steps of the demo">
                {STEPS.map(({ name }, index) => (
                    <button
                        key={name}
                        type="button"
                        aria-pressed={index === step}
                        onClick={() => player.current?.start(index)}
                    >
                        {name}
                    </button>
                ))}
                <button type="button" className="ask-demo-play" onClick={playPause}>
                    {done ? 'Play again' : paused ? 'Play' : 'Pause'}
                </button>
            </div>
            <p className="ask-demo-caption">{STEPS[step]!.caption}</p>
            <div ref={windowRef} className="ask-demo-window" style={{ height: screen.height * scale || undefined }}>
                {width > 0 && (
                    <iframe
                        ref={frameRef}
                        title="Demo of Ask Buwiz"
                        srcDoc="<!doctype html><html lang='en'><head></head><body></body></html>"
                        onLoad={() => void mountPlayer()}
                        style={{ ...screen, transform: `scale(${scale})` }}
                    />
                )}
            </div>
            <p className="ask-demo-note">A preview with sample figures. These answers and drafts are coming soon.</p>
        </div>
    );
}
