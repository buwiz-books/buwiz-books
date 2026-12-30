import answer from './screens/answer.html?raw';
import chatClosedPhone from './screens/chat-closed-phone.html?raw';
import chatClosed from './screens/chat-closed.html?raw';
import chatOpen from './screens/chat-open.html?raw';
import draftCreated from './screens/draft-created.html?raw';
import draft from './screens/draft.html?raw';
import overviewPhone from './screens/overview-phone.html?raw';
import overviewWithDraft from './screens/overview-with-draft.html?raw';
import overview from './screens/overview.html?raw';
import styles from './player.css?raw';

export interface AskDemoEvents {
    onStep: (step: number) => void;
    onPaused: (paused: boolean) => void;
    onDone: () => void;
}

export interface AskDemo {
    start: (step: number) => void;
    setPaused: (paused: boolean) => void;
    setOnScreen: (onScreen: boolean) => void;
    setDark: (dark: boolean) => void;
    stop: () => void;
}

const CURSOR =
    '<svg viewBox="0 0 24 24" width="26" height="26"><path d="M5 3l14 8.5-6.2 1.3L9.5 19z" fill="#000" stroke="#fff" stroke-width="1.6" stroke-linejoin="round"/></svg>';

class Stopped extends Error {}

/** Plays saved Books screens in `frame`, which has its own viewport so the app's breakpoints apply. */
export function mountAskDemo(frame: HTMLIFrameElement, events: AskDemoEvents): AskDemo {
    const doc = frame.contentDocument!;
    const view = frame.contentWindow!;
    const still = view.matchMedia('(prefers-reduced-motion: reduce)').matches;
    let run = 0;
    let paused = false;
    let onScreen = false;

    for (const style of document.querySelectorAll('link[rel="stylesheet"], style')) {
        const copy = doc.importNode(style, true);
        if (style instanceof HTMLLinkElement) (copy as HTMLLinkElement).href = style.href;
        doc.head.append(copy);
    }
    const own = doc.createElement('style');
    own.textContent = styles;
    doc.head.append(own);
    doc.body.className = 'antialiased';
    doc.body.innerHTML = `<div id="app" inert></div><div id="chat"></div><div id="cursor" aria-hidden="true">${CURSOR}</div>`;

    const app = doc.getElementById('app')!;
    const chat = doc.getElementById('chat')!;
    const cursor = doc.getElementById('cursor')!;
    const find = <T extends HTMLElement>(root: ParentNode, selector: string) => root.querySelector<T>(selector)!;
    const isPhone = () => view.innerWidth < 700;

    /** Waits on a clock that stands still while the demo is paused or off screen. */
    const wait = (ms: number) => {
        const mine = run;
        return new Promise<void>((resolve, reject) => {
            let elapsed = 0;
            let last = performance.now();
            const tick = (now: number) => {
                if (mine !== run) return reject(new Stopped());
                if (!paused && onScreen) elapsed += Math.min(now - last, 100);
                last = now;
                if (elapsed >= ms) resolve();
                else requestAnimationFrame(tick);
            };
            requestAnimationFrame(tick);
        });
    };

    const nameTheme = () => {
        const label = doc.documentElement.classList.contains('dark') ? 'Theme: Dark' : 'Theme: Light';
        for (const span of app.querySelectorAll('span')) {
            if (!span.children.length && span.textContent?.startsWith('Theme: ')) span.textContent = label;
        }
    };
    const showPage = (html: string) => {
        app.innerHTML = isPhone() ? overviewPhone : html;
        nameTheme();
    };
    const showChat = (html: string) => {
        chat.innerHTML = html;
        find(chat, 'dialog').setAttribute('open', '');
        for (const part of chat.querySelectorAll<HTMLElement>('header, .ba-compose, footer')) part.inert = true;
        // The demo repeats by itself, so its replies are not announced.
        for (const log of chat.querySelectorAll('[role="log"], [aria-live]')) {
            log.removeAttribute('role');
            log.removeAttribute('aria-live');
        }
    };
    const history = () => find(chat, '.ba-history');
    const setFooter = (text: string) => {
        find(chat, 'footer > span').textContent = text;
    };
    const scrollHistory = (top: number) => history().scrollTo({ top, behavior: still ? 'auto' : 'smooth' });
    const moveTo = (target: Element, across = 0.5) => {
        const box = target.getBoundingClientRect();
        cursor.style.opacity = still ? '0' : '1';
        cursor.style.transform = `translate(${box.left + box.width * across}px, ${box.top + box.height / 2}px)`;
    };
    const press = async () => {
        cursor.classList.add('pressed');
        await wait(150);
        cursor.classList.remove('pressed');
        await wait(120);
    };

    const ask = async (question: string) => {
        showChat(isPhone() ? chatClosedPhone : chatClosed);
        await wait(500);
        const input = find<HTMLTextAreaElement>(chat, 'textarea');
        const send = () => find<HTMLButtonElement>(chat, '.ba-send');
        moveTo(input, 0.25);
        await wait(800);
        await press();
        send().disabled = false;
        for (let length = still ? question.length : 1; length <= question.length; length++) {
            input.value = question.slice(0, length);
            await wait(30);
        }
        await wait(350);
        moveTo(send());
        await wait(650);
        await press();
        showChat(chatOpen);
        find(chat, '.ba-title span').textContent = question;
        send().disabled = true;
        const bubble = doc.createElement('div');
        bubble.className = 'ba-question arrive';
        bubble.textContent = question;
        history().append(bubble);
        setFooter('Working');
        await wait(1400);
    };
    const reply = (html: string, question: string) => {
        history().innerHTML = html;
        const turn = history().firstElementChild as HTMLElement;
        turn.classList.add('arrive');
        find(turn, '.ba-question').textContent = question;
        for (const button of turn.querySelectorAll('button')) button.inert = true;
        return turn;
    };
    const approval = async (button: HTMLButtonElement) => {
        let pressed = false;
        button.classList.add('waiting');
        button.inert = false;
        button.onclick = () => {
            pressed = true;
            if (paused) setPaused(false);
        };
        const pressedWithin = async (ms: number) => {
            for (let waited = 0; waited < ms && !pressed; waited += 100) await wait(100);
        };
        await pressedWithin(3200);
        if (!pressed) {
            moveTo(button);
            await pressedWithin(800);
        }
        if (!pressed) await press();
    };
    /** Replaces the last note of a draft card and puts its header on one line. */
    const tidyDraft = (turn: HTMLElement, note: string) => {
        find(turn, '.ba-card-head').classList.add('flex', 'items-center', 'gap-2');
        const notes = turn.querySelectorAll('.ba-note');
        notes[notes.length - 1]!.textContent = note;
        return notes;
    };

    const steps = [
        async () => {
            showPage(overview);
            const question = 'How did we do this quarter?';
            await ask(question);
            reply(answer, question);
            setFooter('Reply ready');
            scrollHistory(0);
            await wait(2600);
            scrollHistory(history().scrollHeight);
            await wait(1500);
        },
        async () => {
            showPage(overview);
            const question = 'Add the bank fee we missed';
            await ask(question);
            const preview = reply(draft, question);
            tidyDraft(preview, 'Drafts change nothing in your books until you post them.');
            const buttons = preview.querySelectorAll('button');
            const approve = buttons[buttons.length - 1]!;
            approve.className = 'ba-card-btn ba-primary';
            approve.parentElement!.className = 'ba-card-actions';
            setFooter('Waiting for approval');
            scrollHistory(history().scrollHeight);
            await approval(approve);

            const created = reply(draftCreated, question);
            const notes = tidyDraft(created, 'Draft created. Post it when you are ready.');
            notes[notes.length - 2]!.remove();
            find(created, 'button').parentElement!.remove();
            showPage(overviewWithDraft);
            setFooter('Reply ready');
            scrollHistory(0);
            await wait(1800);
        },
    ];

    const setPaused = (next: boolean) => {
        paused = next;
        events.onPaused(next);
    };
    const start = async (step: number) => {
        run++;
        setPaused(false);
        events.onStep(step);
        cursor.style.opacity = '0';
        try {
            await steps[step]!();
            await wait(2600);
            if (step + 1 < steps.length) void start(step + 1);
            else events.onDone();
        } catch (error) {
            if (!(error instanceof Stopped)) throw error;
        }
    };

    return {
        start: (step) => void start(step),
        setPaused,
        setOnScreen: (next) => {
            onScreen = next;
        },
        setDark: (dark) => {
            doc.documentElement.classList.toggle('dark', dark);
            doc.documentElement.dataset.theme = dark ? 'dark' : 'light';
            nameTheme();
        },
        stop: () => {
            run++;
        },
    };
}
