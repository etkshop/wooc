// Guard for asynchronous CRM card requests: only the latest request for the
// currently displayed organization may update the UI.
export function createLatestRequestGuard() {
  let current = 0;
  return {
    begin() { current += 1; return current; },
    isCurrent(token: number) { return token === current; },
    cancel() { current += 1; },
  };
}
