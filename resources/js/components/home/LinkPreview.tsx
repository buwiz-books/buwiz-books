import { useEffect, useRef, useState } from 'react';
import { BuwizLogo } from './BuwizLogo';

const PROFILES = [
    { name: 'Demo Shop', detail: 'TIN •••-•••-456 · Head office', access: 'Owner' },
    { name: 'Demo Shop, Makati', detail: 'TIN •••-•••-456 · Branch 00001', access: 'Owner' },
    { name: 'Santos Trading', detail: 'TIN •••-•••-218 · Shared by the owner', access: 'Can file' },
    { name: 'Reyes Dental Clinic', detail: 'TIN •••-•••-907 · Shared by the owner', access: 'Can view' },
];
const GROUPS = [
    { title: 'You own', profiles: PROFILES.slice(0, 2) },
    { title: 'Shared with you', profiles: PROFILES.slice(2) },
];

type Stage = 'start' | 'pick' | 'linked';

/** Shows how linking will work. It plays once when it is first seen, until the visitor takes over. */
export function LinkPreview() {
    const card = useRef<HTMLDivElement>(null);
    const timers = useRef<number[]>([]);
    const [stage, setStage] = useState<Stage>('start');
    const [picked, setPicked] = useState<string | null>(null);

    const takeOver = () => timers.current.forEach(window.clearTimeout);

    useEffect(() => {
        const seen = new IntersectionObserver(
            ([entry]) => {
                if (!entry!.isIntersecting) return;
                seen.disconnect();
                timers.current = [
                    window.setTimeout(() => setStage('pick'), 1800),
                    window.setTimeout(() => setPicked(PROFILES[0]!.name), 4200),
                    window.setTimeout(() => setStage('linked'), 6200),
                ];
            },
            { threshold: 0.6 },
        );
        seen.observe(card.current!);
        return () => {
            seen.disconnect();
            takeOver();
        };
    }, []);

    const pick = (name: string) => {
        takeOver();
        setPicked(name);
        setStage('pick');
    };
    const goTo = (next: Stage) => {
        takeOver();
        setStage(next);
    };

    return (
        <div ref={card} className="link-card" data-stage={stage}>
            <div className="link-card-head">
                <BuwizLogo product="Forms" />
                <i aria-hidden="true" />
                <BuwizLogo product="Books" />
            </div>
            {stage === 'start' ? (
                <div className="link-card-start">
                    <p>In Buwiz Forms, load the tax profiles your account can open.</p>
                    <button type="button" className="home-button" onClick={() => goTo('pick')}>
                        Load my tax profiles
                    </button>
                </div>
            ) : (
                <>
                    {GROUPS.map(({ title, profiles }) => (
                        <div key={title} role="group" aria-label={title}>
                            <p className="link-card-group">{title}</p>
                            {profiles.map(({ name, detail, access }) => (
                                <button
                                    key={name}
                                    type="button"
                                    className="tax-profile"
                                    aria-pressed={picked === name}
                                    onClick={() => pick(name)}
                                >
                                    <b>{name}</b>
                                    <small>{detail}</small>
                                    <em>{access}</em>
                                </button>
                            ))}
                        </div>
                    ))}
                    <div className="link-card-foot">
                        <button
                            type="button"
                            className="home-button"
                            disabled={!picked || stage === 'linked'}
                            onClick={() => goTo('linked')}
                        >
                            {stage === 'linked' ? 'Linked' : picked ? 'Link its Buwiz Books' : 'Pick a tax profile'}
                        </button>
                        <p aria-live="polite">
                            {stage === 'linked'
                                ? `Buwiz Forms now fills in ${picked} from its Buwiz Books.`
                                : 'A preview with sample names.'}
                        </p>
                    </div>
                </>
            )}
        </div>
    );
}
