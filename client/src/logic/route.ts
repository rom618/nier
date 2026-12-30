import type { ConversationEvent, Item } from "../api/types";
import type { ItemAnswerIn } from "../api/types";

export function routeAnswer(topicId?: number, text?: string): ItemAnswerIn {
  const out: ItemAnswerIn = { choice: "send" };
  if (topicId !== undefined) out.topic_id = topicId;
  if (text !== undefined) out.text = text;
  return out;
}

export function useInsteadNote(name: string): string {
  return `A similar topic exists: ${name}. Use it instead of making a new topic.`;
}

/** The open cards of each reply of Chat: those made after the same message. */
export function replyGroups(cards: Item[], events: Pick<ConversationEvent, "kind" | "ts">[]): Item[][] {
  const asked = events.filter((e) => e.kind === "user_text").map((e) => e.ts);
  const groups = new Map<number, Item[]>();
  for (const card of cards) {
    const reply = asked.filter((ts) => ts <= card.created).length;
    groups.set(reply, [...(groups.get(reply) ?? []), card]);
  }
  return [...groups.values()];
}
