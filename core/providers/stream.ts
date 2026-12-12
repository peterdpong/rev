import type { AgentEvent } from '../types';
import { MAX_EVENT_TEXT_LENGTH } from './types';

export function createMessageStream(
  emit: (event: AgentEvent) => void,
  maxLength = MAX_EVENT_TEXT_LENGTH,
) {
  const texts = new Map<string, string>();
  return {
    append(id: string, delta: string) {
      if (!delta) {
        return;
      }
      const text = ((texts.get(id) || '') + delta).slice(0, maxLength);
      texts.set(id, text);
      emit({ kind: 'message', id, text });
    },
    set(id: string, text: string) {
      const bounded = text.slice(0, maxLength);
      texts.set(id, bounded);
      emit({ kind: 'message', id, text: bounded });
    },
  };
}
