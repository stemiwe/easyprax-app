// "Wirklich löschen?"-style questions as a promise; the dialog itself is rendered once by ConfirmHost.svelte.

/** `points`: optional bullet list shown under the text (one fact each). */
export interface Question { text: string; ok: string; danger: boolean; points: string[]; resolve: (yes: boolean) => void }

export const confirmState = $state<{ question: Question | null }>({ question: null });

export function ask(text: string, ok = "OK", danger = false, points: string[] = []): Promise<boolean> {
  confirmState.question?.resolve(false);
  return new Promise((resolve) => {
    confirmState.question = { text, ok, danger, points, resolve };
  });
}

export function answer(yes: boolean): void {
  const q = confirmState.question;
  confirmState.question = null;
  q?.resolve(yes);
}
