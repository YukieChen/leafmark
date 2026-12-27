// One live editor, but queued writes can outlive the tab that sent them.
export function createEditBuffer(activeTabId) {
  let generation = 0;
  let local = 0;
  let synced = 0;
  let timer = null;
  let tail = null;
  let byTab = new Map();
  const pendingContent = new Map();

  const captureToken = (tabId = activeTabId()) => ({ tabId, generation, seq: local });
  const isTokenCurrent = token =>
    token.tabId === activeTabId() && token.generation === generation && token.seq === local;
  const hasInput = () => timer !== null || local > synced;
  const hasAnyPending = () => hasInput() || tail !== null;

  function cancelDebounce() {
    clearTimeout(timer);
    timer = null;
  }

  function markEdit(delay, flush) {
    cancelDebounce();
    local++;
    const token = captureToken();
    timer = setTimeout(() => {
      if (!isTokenCurrent(token)) return;
      timer = null;
      return flush(token);
    }, delay);
  }

  function bindTab(tabId, promise, content) {
    byTab.set(tabId, promise);
    pendingContent.set(tabId, content);
    const clear = () => {
      if (byTab.get(tabId) !== promise) return;
      byTab.delete(tabId);
      pendingContent.delete(tabId);
    };
    promise.then(clear, clear);
  }

  function trackFlush(tabId, promise, content) {
    tail = promise;
    if (tabId != null) bindTab(tabId, promise, content);
    const clear = () => { if (tail === promise) tail = null; };
    promise.then(clear, clear);
    return promise;
  }

  function resetForTab() {
    cancelDebounce();
    generation++;
    local = synced = 0;
  }

  return {
    captureToken, isTokenCurrent, markEdit, cancelDebounce, resetForTab,
    hasInput, hasAnyPending, trackFlush, bindTab,
    // Each flush chains onto its predecessor, even across editor generations.
    captureFlushBarrier: () => tail,
    isLatestFlush: (tabId, promise) => byTab.get(tabId) === promise,
    getPendingContent: id => pendingContent.get(id),
    hasPendingForTab: id => (id === activeTabId() && hasInput()) || byTab.has(id),
    needsFlush: token => hasAnyPending() &&
      (!token || (token.generation === generation && synced < token.seq)),
    acknowledge(token) {
      if (token.generation === generation) synced = Math.max(synced, token.seq);
    },
    get debounceTimer() { return timer; },
    set debounceTimer(value) { timer = value; },
    get inFlight() { return tail; },
    set inFlight(value) { tail = value; },
    get flushByTab() { return byTab; },
    set flushByTab(value) { byTab = value; },
  };
}
