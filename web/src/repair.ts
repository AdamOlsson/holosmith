// The repair session's opening-message delivery rule: one send-once message per session, sent to an idle terminal
// as one line, retained while the terminal is starting or running or the socket refused it, dropped when the session
// reaches a terminal state, and deleted only after a send the socket accepted. Pure, so `npm test` measures it
// without a browser (ADR-0216).

import type { SessionState } from "./copy.ts";

export function deliverRepairMessage(
  pending: Map<string, string>,
  id: string,
  status: SessionState,
  send: (text: string) => boolean,
): boolean {
  if (status === "error" || status === "stopped" || status === "deleting") {
    pending.delete(id);
    return false;
  }
  if (status !== "idle") {
    return false;
  }
  const message = pending.get(id);
  if (message === undefined) {
    return false;
  }
  if (!send(`${message}\r`)) {
    return false;
  }
  pending.delete(id);
  return true;
}
