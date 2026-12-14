import { afterEach, describe, expect, it, vi } from 'vitest';
import { listen, type Recognition } from './speech';

function voice(live = true) {
    vi.useFakeTimers();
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
