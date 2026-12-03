import { onScopeDispose, shallowRef, watch } from "vue";

interface ConfirmationOptions {
  title: string;
  detail?: string;
  confirmLabel: string;
  cancelLabel?: string;
  destructive?: boolean;
}

export const confirmation = shallowRef<(ConfirmationOptions & { answer: (accepted: boolean) => void }) | null>(null);

export function useConfirmation() {
  let cancelPending: (() => void) | undefined;
  onScopeDispose(() => cancelPending?.());

  return (options: ConfirmationOptions, valid: () => boolean = () => true): Promise<boolean> => {
    if (!valid()) return Promise.resolve(false);
    confirmation.value?.answer(false);
    return new Promise(resolve => {
      const stop = watch(valid, stillValid => {
        if (!stillValid) answer(false);
      }, { flush: "sync" });
      function answer(accepted: boolean) {
        if (confirmation.value?.answer !== answer) return;
        stop();
        cancelPending = undefined;
        confirmation.value = null;
        resolve(accepted && valid());
      }
      cancelPending = () => answer(false);
      confirmation.value = { ...options, answer };
    });
  };
}
