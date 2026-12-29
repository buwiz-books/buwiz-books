import { Link, usePage } from '@inertiajs/react';
import { useEffect, useRef, useState } from 'react';

import laravel from '../../images/laravel.svg';
import sky from '../../images/sky.webp';
import type { SharedProps } from '@/types/books';

interface Props {
    laravelVersion: string;
}

const docs = 'https://laravel.com/rust/docs';

export default function Welcome({ laravelVersion }: Props) {
    const { sign_up_open: signUpOpen } = usePage<SharedProps>().props;

    return (
        <>
            <div className="relative flex min-h-screen flex-col items-center justify-center overflow-hidden bg-white text-[#706f6c]">
                <Terrain />

                <main className="relative z-10 flex flex-col items-center px-6 text-center">
                    <h1 className="max-w-xl text-3xl font-semibold text-zinc-800 sm:text-4xl">Buwiz Books</h1>
                    <p className="mt-3 max-w-md text-sm text-zinc-600 sm:text-base">
                        Sign in to continue to your workspace.
                    </p>
                    <div className="mt-7 flex flex-col items-center gap-3 sm:flex-row">
                        <Link
                            href="/login"
                            className="rounded-lg bg-emerald-700 px-5 py-2.5 text-sm font-semibold text-white shadow-sm transition hover:bg-emerald-800 focus:outline-none focus-visible:ring-2 focus-visible:ring-emerald-600 focus-visible:ring-offset-2"
                        >
                            Sign in
                        </Link>
                        {signUpOpen && (
                            <Link
                                href="/register"
                                className="rounded-lg border border-zinc-300 bg-white/80 px-5 py-2.5 text-sm font-medium text-zinc-700 transition hover:bg-white focus:outline-none focus-visible:ring-2 focus-visible:ring-emerald-600 focus-visible:ring-offset-2"
                            >
                                Create an account
                            </Link>
                        )}
                    </div>
                </main>

                <footer className="absolute inset-x-0 bottom-6 flex items-center justify-center gap-4">
                    <img
                        src={laravel}
                        alt="Laravel"
                        title={`Laravel for Rust v${laravelVersion}`}
                        className="h-6 w-auto opacity-65"
                    />
                    <a
                        href={docs}
                        target="_blank"
                        className="font-medium text-zinc-400 underline decoration-zinc-500/30 underline-offset-4 transition hover:decoration-zinc-500 text-[11px]"
                    >
                        Documentation
                    </a>
                </footer>
            </div>
        </>
    );
}

/** Draws the WebGPU terrain, keeping the sky image for browsers without WebGPU. */
function Terrain() {
    const canvas = useRef<HTMLCanvasElement>(null);
    const [rendering, setRendering] = useState(false);

    useEffect(() => {
        let stop: (() => void) | undefined;
        let cancelled = false;

        import('../welcome/terrain')
            .then(({ renderTerrain }) => {
                if (cancelled || !canvas.current) return;
                return renderTerrain(canvas.current);
            })
            .then((dispose) => {
                if (!dispose) return;
                if (cancelled) return dispose();
                stop = dispose;
                setRendering(true);
            })
            .catch(() => undefined);

        return () => {
            cancelled = true;
            stop?.();
        };
    }, []);

    return (
        <>
            {!rendering && (
                <div
                    className="absolute inset-0 bg-cover bg-top bg-no-repeat opacity-20"
                    style={{ backgroundImage: `url(${sky})` }}
                />
            )}
            <canvas ref={canvas} aria-hidden className="pointer-events-none absolute inset-0 size-full" />
        </>
    );
}
