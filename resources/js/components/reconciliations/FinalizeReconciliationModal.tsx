import { useEffect, useState } from 'react';
import { ConfirmModal } from '@/components/shared/ConfirmModal';
import { inputClass, labelClass } from '@/components/transactions/constants';
import { safeMoneyToMinorUnits } from '@/components/transactions/helpers';
import { formatMoney, getCurrencyMeta } from '@/lib/money';

interface FinalizeReconciliationModalProps {
    open: boolean;
    openingBalance: string;
    previousClosingBalance?: string | null;
    currency: string;
    isBusy: boolean;
    onCancel: () => void;
    onConfirm: (reason: string | null) => void;
}

export function FinalizeReconciliationModal({
    open,
    openingBalance,
    previousClosingBalance,
    currency,
    isBusy,
    onCancel,
    onConfirm,
}: FinalizeReconciliationModalProps) {
    const [reason, setReason] = useState('');
    useEffect(() => {
        if (open) setReason('');
    }, [open]);

    const { minorUnits } = getCurrencyMeta(currency);
    const needsReason =
        previousClosingBalance != null &&
        safeMoneyToMinorUnits(previousClosingBalance, minorUnits) !== safeMoneyToMinorUnits(openingBalance, minorUnits);

    return (
        <ConfirmModal
            open={open}
            onCancel={onCancel}
            onConfirm={() => onConfirm(needsReason ? reason.trim() : null)}
            title="Finalize reconciliation?"
            message={
                <div className="space-y-3">
                    <p>
                        Finalizing locks all cleared journal lines against voiding or amendment until the reconciliation
                        is reopened.
                    </p>
                    {needsReason && (
                        <div className="space-y-2">
                            <p>
                                The opening balance ({formatMoney(openingBalance, currency)}) differs from the closing
                                balance of the previous reconciliation ({formatMoney(previousClosingBalance, currency)}
                                ). The reason is kept in the activity log.
                            </p>
                            <label htmlFor="recon-opening-reason" className={labelClass}>
                                Reason for the different opening balance *
                            </label>
                            <textarea
                                id="recon-opening-reason"
                                rows={3}
                                required
                                value={reason}
                                onChange={(e) => setReason(e.target.value)}
                                placeholder="e.g. The account was not reconciled in October"
                                className={inputClass}
                            />
                        </div>
                    )}
                </div>
            }
            confirmLabel="Finalize Reconciliation"
            confirmDisabled={needsReason && !reason.trim()}
            isLoading={isBusy}
        />
    );
}
