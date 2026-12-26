import { canManageWorkspace } from '@/types/books';
import type { WebhookEndpointItem, WorkspaceApiTokenItem, WorkspaceInvitation, WorkspaceRole } from '@/types/books';

export interface MemberAccess {
    tokens: WorkspaceApiTokenItem[];
    webhooks: WebhookEndpointItem[];
    invitations: WorkspaceInvitation[];
}

export function hasEnded(token: WorkspaceApiTokenItem): boolean {
    return Boolean(token.expires_at) && new Date(token.expires_at as string) <= new Date();
}

/** What a member set up that stops working in their new role, or without a role when they leave. */
export function accessThatEnds(userId: string, role: WorkspaceRole | null, access: MemberAccess): MemberAccess {
    const keepsAccess = role !== null && canManageWorkspace(role);
    return {
        tokens: keepsAccess
            ? []
            : access.tokens.filter((token) => token.created_by === userId && !token.revoked_at && !hasEnded(token)),
        webhooks: keepsAccess ? [] : access.webhooks.filter((hook) => hook.created_by === userId && hook.is_active),
        invitations: access.invitations.filter(
            (invite) =>
                invite.invited_by === userId &&
                invite.status === 'pending' &&
                (!keepsAccess || (invite.role === 'owner' && role !== 'owner')),
        ),
    };
}

export function endsAnything({ tokens, webhooks, invitations }: MemberAccess): boolean {
    return tokens.length + webhooks.length + invitations.length > 0;
}

export function EndingTokensAndWebhooks({ tokens, webhooks }: Pick<MemberAccess, 'tokens' | 'webhooks'>) {
    return (
        <>
            {tokens.length > 0 && (
                <p>
                    Their API tokens stop working for good, so the apps that use them need new ones:{' '}
                    <strong>{tokens.map((token) => token.name).join(', ')}</strong>.
                </p>
            )}
            {webhooks.length > 0 && (
                <p>
                    Their webhooks are paused until someone resumes them:{' '}
                    <strong>{webhooks.map((hook) => hook.url).join(', ')}</strong>.
                </p>
            )}
        </>
    );
}
