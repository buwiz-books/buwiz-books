import type { ReactNode } from 'react';
import { Link, usePage } from '@inertiajs/react';
import { canManageWorkspace, workspacePath, type SharedProps } from '@/types/books';

interface NoticeProps {
    onOpen?: () => void;
}

/** The slug of the workspace when this person may change its AI settings. */
function useManagedWorkspace() {
    const { workspace } = usePage<SharedProps>().props;
    return workspace && canManageWorkspace(workspace.role) ? workspace.slug : null;
}

function SettingsLink({ slug, onOpen, children }: NoticeProps & { slug: string; children: ReactNode }) {
    return (
        <Link
            href={workspacePath(slug, '/settings?tab=ai')}
            onClick={onOpen}
            className="font-semibold underline underline-offset-2"
        >
            {children}
        </Link>
    );
}

export function AiModelMissing({ model = 'text', onOpen }: NoticeProps & { model?: 'text' | 'vision' }) {
    const slug = useManagedWorkspace();
    if (!slug) return <>Ask an admin to set a default {model} model in AI settings.</>;
    return (
        <>
            Choose a {model} model in{' '}
            <SettingsLink slug={slug} onOpen={onOpen}>
                AI settings
            </SettingsLink>
            .
        </>
    );
}

export function AiTurnedOff({ children, onOpen }: NoticeProps & { children: ReactNode }) {
    const slug = useManagedWorkspace();
    return (
        <>
            {children}
            {slug && (
                <>
                    {' '}
                    <SettingsLink slug={slug} onOpen={onOpen}>
                        Open AI settings
                    </SettingsLink>
                </>
            )}
        </>
    );
}
