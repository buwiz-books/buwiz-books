import { ConfirmModal } from '@/components/shared/ConfirmModal';

interface CancelReconciliationModalProps {
    open: boolean;
    isBusy: boolean;
    onKeep: () => void;
    onConfirm: () => void;
}

export function CancelReconciliationModal({ open, isBusy, onKeep, onConfirm }: CancelReconciliationModalProps) {
    return (
        <ConfirmModal
            open={open}
            onCancel={onKeep}
            onConfirm={onConfirm}
            title="Cancel this reconciliation?"
            subtitle="This can’t be undone"
            message={
                <div className="space-y-3">
                    <p>
                        All its matches are released. The stored bank statement and the pictures of its pages are
                        deleted right away, and its lines that still wait in the review list go too. A page stays as
                        proof while a line on it is a journal entry.
                    </p>
                    <p>
                        Your journal entries don’t change. The reconciliation stays in the list as Cancelled, and you
                        can start this month again.
                    </p>
                </div>
            }
            confirmLabel="Cancel reconciliation"
            cancelLabel="Keep it"
            isLoading={isBusy}
        />
    );
}
