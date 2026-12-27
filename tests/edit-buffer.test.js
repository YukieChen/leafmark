import { expect, test } from "bun:test";
import { createEditBuffer } from "../frontend/modules/edit-buffer.js";

for (const failure of ["false", "reject"]) {
  test(`#111 ${failure} releases the transport but retains outgoing text until ACK`, async () => {
    let active = 0;
    const buffer = createEditBuffer(() => active);
    const write = Promise.withResolvers();
    buffer.trackFlush(0, write.promise, "unsynced A");
    active = 1;
    buffer.resetForTab();
    if (failure === "reject") {
      write.reject(new Error("offline"));
      await expect(write.promise).rejects.toThrow("offline");
    } else {
      write.resolve(false);
      await write.promise;
    }
    expect(buffer.inFlight).toBeNull();
    expect(buffer.flushByTab.has(0)).toBe(false);
    expect(buffer.getPendingContent(0)).toBe("unsynced A");
    expect(buffer.hasPendingForTab(0)).toBe(true);
    expect(buffer.hasAnyPending()).toBe(true);
    expect(buffer.getFailedTabs()).toEqual([[0, "unsynced A"]]);
    await buffer.trackFlush(0, Promise.resolve(true), "unsynced A");
    expect(buffer.getPendingContent(0)).toBeUndefined();
    expect(buffer.getFailedTabs()).toEqual([]);
    expect(buffer.hasPendingForTab(0)).toBe(false);
    expect(buffer.hasAnyPending()).toBe(false);
  });
}

test("#111 explicit discard clears only the selected failed tab, including empty edits", async () => {
  const buffer = createEditBuffer(() => 1);
  await buffer.trackFlush(0, Promise.resolve(false), "");
  await buffer.trackFlush(1, Promise.resolve(false), "B");
  expect(buffer.getPendingContent(0)).toBe("");
  buffer.clearTab(0);
  expect(buffer.hasPendingForTab(0)).toBe(false);
  expect(buffer.getPendingContent(0)).toBeUndefined();
  expect(buffer.getFailedTabs()).toEqual([[1, "B"]]);
  buffer.clearTab(1);
  expect(buffer.hasAnyPending()).toBe(false);
});

test("#111 discarding an in-flight tab detaches its late rejection without disturbing another write", async () => {
  const buffer = createEditBuffer(() => 1);
  const old = Promise.withResolvers();
  const other = Promise.withResolvers();
  buffer.trackFlush(0, old.promise, "late");
  buffer.trackFlush(1, other.promise, "B");
  buffer.clearTab(0);
  expect(buffer.hasPendingForTab(0)).toBe(false);
  expect(buffer.getPendingContent(0)).toBeUndefined();
  old.reject(new Error("closed"));
  await expect(old.promise).rejects.toThrow("closed");
  expect(buffer.getFailedTabs()).toEqual([]);
  expect(buffer.isLatestFlush(1, other.promise)).toBe(true);
  expect(buffer.getPendingContent(1)).toBe("B");
  other.resolve(true);
  await other.promise;
  expect(buffer.hasAnyPending()).toBe(false);
});

test("a late acknowledgement cannot sync a new editor at the same sequence", () => {
  const buffer = createEditBuffer(() => 0);
  buffer.markEdit(80, () => {});
  const old = buffer.captureToken(0);
  buffer.resetForTab();
  buffer.markEdit(80, () => {});
  buffer.cancelDebounce();
  buffer.acknowledge(old);
  expect(buffer.isTokenCurrent(old)).toBe(false);
  expect(buffer.hasPendingForTab(0)).toBe(true);
  buffer.acknowledge(buffer.captureToken(0));
  expect(buffer.hasAnyPending()).toBe(false);
});

test("only the last queued flush releases a tab after switching editors", async () => {
  let active = 0;
  const buffer = createEditBuffer(() => active);
  const first = Promise.withResolvers();
  const last = Promise.withResolvers();
  buffer.trackFlush(0, first.promise);
  buffer.trackFlush(0, last.promise);
  active = 1;
  buffer.resetForTab();
  first.resolve();
  await first.promise;
  expect(buffer.hasPendingForTab(0)).toBe(true);
  expect(buffer.hasPendingForTab(1)).toBe(false);
  expect(buffer.hasAnyPending()).toBe(true);
  last.reject(new Error("sync failed"));
  await expect(last.promise).rejects.toThrow("sync failed");
  expect(buffer.hasPendingForTab(0)).toBe(false);
  expect(buffer.hasAnyPending()).toBe(false);
});
