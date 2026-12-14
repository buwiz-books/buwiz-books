import { useEffect, useState } from 'react';
import { createPortal } from 'react-dom';
import { AtSign } from 'lucide-react';
import type { ContextItem } from './api';

export function HoverAttach({
    available,
    attach,
}: {
    available: Map<string, ContextItem>;
    attach: (item: ContextItem) => void;
}) {
    const [target, setTarget] = useState<HTMLElement | null>(null);
    useEffect(() => {
        function clear() {
            setTarget(null);
        }
        function hover(event: PointerEvent) {
            if (
                event.pointerType !== 'mouse' ||
                !(event.target instanceof Element) ||
                event.target.closest('.ba-attach')
            )
                return;
            setTarget(event.target.closest<HTMLElement>('[data-assistant]'));
        }
        document.addEventListener('pointerover', hover);
        window.addEventListener('scroll', clear, true);
        window.addEventListener('resize', clear);
        return () => {
            document.removeEventListener('pointerover', hover);
            window.removeEventListener('scroll', clear, true);
            window.removeEventListener('resize', clear);
        };
    }, []);
    if (!target?.isConnected) return null;
    const item = available.get(target.dataset.assistant ?? '');
    if (!item) return null;
    const slot = target.querySelector<HTMLElement>('[data-assistant-slot]');
    const bounds = target.getBoundingClientRect();
    const name = `Attach ${item.label} to Books`;
    const button = (
        <button
            type="button"
            className="ba-attach"
            title={name}
            aria-label={name}
            style={
                slot
                    ? undefined
                    : {
                          left: Math.min(window.innerWidth - 36, bounds.right),
                          top: bounds.top + Math.min(bounds.height / 2, 22) - 15,
                      }
            }
            onClick={() => {
                setTarget(null);
                attach(item);
            }}
        >
            <AtSign size={16} />
        </button>
    );
    return slot ? createPortal(button, slot) : button;
}
