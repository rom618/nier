import type { Item } from "../api/types";
import { type ListenerProposal, proposalFacts } from "../logic/listeners";
import { t } from "../lang";

/** What Accept would add or change, commands and prompts in full. */
export function ListenerCard({ item, proposal }: { item: Item; proposal: ListenerProposal }) {
  return (
    <div className="prev lcard" data-listener-card={item.id}>
      <dl>
        {proposalFacts(proposal).map((f) => (
          <div key={f.label}>
            <dt>{t(f.label)}</dt>
            {f.before && (
              <dd className="was">
                {t("Before: {words}", { words: f.before.words })}
                {f.before.code && <code>{f.before.code}</code>}
              </dd>
            )}
            {f.now && (
              <dd>
                {f.before ? t("Now: {words}", { words: f.now.words }) : f.now.words}
                {f.now.code && <code>{f.now.code}</code>}
              </dd>
            )}
          </div>
        ))}
      </dl>
    </div>
  );
}
