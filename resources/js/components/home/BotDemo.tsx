import { useEffect, useRef, useState } from 'react';

/** The Buwiz Bot demo of the Buwiz Forms site. It is a static page, so its styles stay out of this app. */
export function BotDemo({ dark }: { dark: boolean }) {
    const frame = useRef<HTMLIFrameElement>(null);
    const onScreen = useRef(false);
    const [height, setHeight] = useState(1100);
    const [firstTheme] = useState(dark ? 'dark' : 'light');

    const tell = (message: { dark?: boolean; onScreen?: boolean }) =>
        frame.current?.contentWindow?.postMessage(message, window.location.origin);

    useEffect(() => {
        const resize = (event: MessageEvent) => {
            if (event.source === frame.current?.contentWindow && typeof event.data?.botDemoHeight === 'number') {
                setHeight(event.data.botDemoHeight);
            }
        };
        const visibility = new IntersectionObserver(
            ([entry]) => {
                onScreen.current = entry!.isIntersecting;
                tell({ onScreen: onScreen.current });
            },
            { threshold: 0.15 },
        );
        window.addEventListener('message', resize);
        visibility.observe(frame.current!);
        return () => {
            window.removeEventListener('message', resize);
            visibility.disconnect();
        };
    }, []);

    useEffect(() => tell({ dark }), [dark]);

    return (
        <iframe
            ref={frame}
            className="bot-demo"
            src={`/home/buwiz-bot/index.html?theme=${firstTheme}`}
            loading="lazy"
            title="Buwiz Bot demo: connect, tax profiles, prepare, submit, confirmation and pay"
            style={{ height, colorScheme: dark ? 'dark' : 'light' }}
            onLoad={() => tell({ dark, onScreen: onScreen.current })}
        />
    );
}
