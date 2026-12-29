import { runAgain } from "../store/actions";
import { useStore } from "../store/store";
import { adminWordsOf } from "../store/selectors";
import { Btn } from "./Primitives";

export function RunAgain({ id, sudo }: { id: number; sudo: boolean }) {
  const busy = useStore((s) => {
    const item = s.items.find((i) => i.id === id);
    return !!item && !item.closed?.fail;
  });
  const admin = useStore(adminWordsOf);
  if (busy) return null;
  return (
    <Btn small data-act="runagain" title={sudo ? admin.asks : undefined} onClick={() => void runAgain(id)}>
      Run again
    </Btn>
  );
}
